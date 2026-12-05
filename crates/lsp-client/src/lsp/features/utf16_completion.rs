//! Typed LSP completion for a host that owns request routing and eligibility.

use std::{
    fmt,
    ops::Range as UnitRange,
    sync::{Arc, LazyLock},
};

use codemirror_autocomplete::{
    Snippet,
    autocomplete::utf16::{
        Completion, CompletionValidity, PickedCompletion, apply_picked_completion,
        insert_completion_text,
    },
    snippet::utf16::apply_snippet_completion,
};
use codemirror_state::{
    Assoc, MapMode, RangeTouch,
    utf16::{
        ChangeDesc, ChangeSpec, EditorState, Extension, Facet, PreparedTransaction, TextInput,
        TransactionChanges, TransactionSpec, write_json_string,
    },
};

use super::{FeatureError, InsertTextFormat, completion::option_kind};
use crate::lsp::{
    LspError, Position, Range, Utf16DocumentId, Utf16DocumentWorkspace, Utf16TextEdit,
    Utf16WorkspaceFile,
    position::{unit_position, unit_range},
    utf16_workspace::Utf16RequestSnapshot,
};

mod wire;

/// Stock request context. A trigger character is the single UTF-16 unit read
/// by the pinned source, which can be an isolated surrogate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Utf16CompletionTrigger {
    Invoked,
    Character(u16),
}

impl Utf16CompletionTrigger {
    /// The LSP `CompletionTriggerKind` value.
    pub fn kind(self) -> u8 {
        match self {
            Self::Invoked => 1,
            Self::Character(_) => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Utf16CompletionEditRange {
    Single(Range),
    InsertReplace { insert: Range, replace: Range },
}

impl Utf16CompletionEditRange {
    fn insert_range(self) -> Range {
        match self {
            Self::Single(range) | Self::InsertReplace { insert: range, .. } => range,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16CompletionEdit {
    pub range: Utf16CompletionEditRange,
    pub new_text: Vec<u16>,
}

/// Inert completion documentation. Keep a bare string distinct from a
/// `MarkupContent` with an empty value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Utf16CompletionDocumentation {
    String(Vec<u16>),
    PlainText(Vec<u16>),
    Markdown(Vec<u16>),
}

/// Typed fields used by the native completion adapter. Text fields are not
/// decoded to Unicode scalar values. Omitted or null fields are `None`. There is no
/// `command` field: the pinned source does not use it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Utf16ServerCompletionItem {
    pub label: Vec<u16>,
    pub filter_text: Option<Vec<u16>>,
    pub sort_text: Option<Vec<u16>>,
    pub detail: Option<Vec<u16>>,
    pub kind: Option<u32>,
    pub documentation: Option<Utf16CompletionDocumentation>,
    pub insert_text: Option<Vec<u16>>,
    pub text_edit_text: Option<Vec<u16>>,
    pub text_edit: Option<Utf16CompletionEdit>,
    pub insert_text_format: Option<InsertTextFormat>,
    /// Raw UTF-16 strings. An explicit empty list overrides the list default.
    pub commit_characters: Option<Vec<Vec<u16>>>,
    /// For a plain item, an explicit list (even empty) selects the pin's
    /// side-edit apply path. Snippets ignore this list.
    pub additional_text_edits: Option<Vec<Utf16TextEdit>>,
}

/// Normalize an array reply to a list with no defaults and `is_incomplete`
/// false.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Utf16ServerCompletionList {
    pub items: Vec<Utf16ServerCompletionItem>,
    pub is_incomplete: bool,
    pub default_edit_range: Option<Utf16CompletionEditRange>,
    pub default_insert_text_format: Option<InsertTextFormat>,
    /// Raw UTF-16 strings from `itemDefaults.commitCharacters`, if present.
    pub default_commit_characters: Option<Vec<Vec<u16>>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16CompletionItem {
    pub display_label: Vec<u16>,
    pub filter_label: Vec<u16>,
    pub sort_text: Option<Vec<u16>>,
    pub detail: Option<Vec<u16>>,
    pub kind: Option<u32>,
    /// The host renders this inert value. This adapter does not produce HTML.
    pub documentation: Option<Utf16CompletionDocumentation>,
    /// Text selected by the source. The plain string picker, used without
    /// a side-edit list, falls back from an empty string to the filter label.
    pub insert_text: Vec<u16>,
    pub insert_text_format: InsertTextFormat,
    /// The item's override, not the list default. `None` inherits the default.
    pub commit_characters: Option<Vec<Vec<u16>>>,
    additional_text_edits: Option<Vec<Utf16TextEdit>>,
}

#[derive(Clone)]
struct ConfiguredValidity(CompletionValidity);

impl fmt::Debug for ConfiguredValidity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ConfiguredValidity(..)")
    }
}

static COMPLETION_VALIDITY: LazyLock<Facet<ConfiguredValidity, Option<ConfiguredValidity>>> =
    LazyLock::new(|| Facet::new(|inputs: &[&ConfiguredValidity]| inputs.first().copied().cloned()));

/// Set the whole-range reuse rule for complete UTF-16 LSP lists. A pure native
/// predicate replaces CodeMirror's configured regular expression. It receives
/// the exact UTF-16 slice rendered with the current state's line separator,
/// its document range, and the current state.
///
/// The first rule in extension precedence order wins. A request captures it
/// before the reply arrives. This installs no source and queues no requests.
pub fn completion_valid_for_utf16(
    predicate: impl Fn(&[u16], UnitRange<usize>, &EditorState) -> bool + Send + Sync + 'static,
) -> Extension {
    COMPLETION_VALIDITY.of(ConfiguredValidity(Arc::new(predicate)))
}

#[derive(Debug)]
enum Validity {
    Prefixes(Vec<Vec<u16>>),
    Configured(ConfiguredValidity),
}

impl Validity {
    fn from_items(items: &[Utf16CompletionItem]) -> Self {
        // The pin samples every ceil(item count / 50)th item in response order.
        let mut prefixes = Vec::new();
        for item in items.iter().step_by(items.len().div_ceil(50).max(1)) {
            let text = &item.insert_text;
            let end = text.iter().position(is_word_unit).unwrap_or(text.len());
            let prefix = &text[..end];
            if !prefix.is_empty() && !prefixes.iter().any(|known| known == prefix) {
                prefixes.push(prefix.to_vec());
            }
        }
        Self::Prefixes(prefixes)
    }

    fn matches(&self, text: &[u16], range: UnitRange<usize>, state: &EditorState) -> bool {
        match self {
            Self::Configured(predicate) => (predicate.0)(text, range, state),
            Self::Prefixes(prefixes) => {
                let word = |suffix: &[u16]| suffix.iter().all(is_word_unit);
                word(text)
                    || prefixes
                        .iter()
                        .any(|prefix| text.strip_prefix(prefix.as_slice()).is_some_and(word))
            }
        }
    }
}

fn is_word_unit(unit: &u16) -> bool {
    u8::try_from(*unit).is_ok_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Typed request in the original open lifetime. The caller retains it until
/// the matching reply. This does not send requests or select triggers.
#[derive(Debug)]
pub struct Utf16CompletionRequest {
    snapshot: Utf16RequestSnapshot,
    source_offset: usize,
    position: Position,
    trigger: Utf16CompletionTrigger,
    word: Option<UnitRange<usize>>,
    validity: Option<ConfiguredValidity>,
}

/// Prepare the request at an exact offset on the stored lines, including at
/// a surrogate interior. Return `None` past EOF. Flush pending edits first.
/// `state` must contain the synchronized text, with the same stored breaks;
/// its language data supplies the fallback word range at request time.
/// The caller checks the capability and sends the encoded parameters.
pub fn completion_request_utf16(
    workspace: &Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    state: &EditorState,
    source_offset: usize,
    trigger: Utf16CompletionTrigger,
) -> Result<Option<Utf16CompletionRequest>, FeatureError> {
    let file = workspace
        .file(id)
        .ok_or_else(|| LspError::MissingDocument(id.uri().into()))?;
    if file.has_pending_changes() {
        return Err(FeatureError::UnsyncedDocument(id.uri().into()));
    }
    if state.text() != file.synced() {
        return Err(LspError::InvalidChangeSet.into());
    }
    let Some(position) = unit_position(file.synced(), source_offset)? else {
        return Ok(None);
    };
    Ok(Some(Utf16CompletionRequest {
        snapshot: file.request_snapshot(),
        source_offset,
        position,
        trigger,
        word: state.word_range_at(source_offset),
        validity: state
            .facet(&COMPLETION_VALIDITY)
            .map_err(|_| LspError::InvalidChangeSet)?
            .as_ref()
            .clone(),
    }))
}

impl Utf16CompletionRequest {
    pub fn method(&self) -> &'static str {
        "textDocument/completion"
    }

    pub fn capability(&self) -> &'static str {
        "completionProvider"
    }

    pub fn uri(&self) -> &str {
        self.snapshot.id().uri()
    }

    pub fn version(&self) -> i32 {
        self.snapshot.version
    }

    pub fn position(&self) -> Position {
        self.position
    }

    pub fn trigger(&self) -> Utf16CompletionTrigger {
        self.trigger
    }

    /// Encode the parameters for a host-owned transport. An isolated trigger
    /// unit is a JSON escape, not a replacement character.
    pub fn params_json(&self) -> String {
        let mut json = String::new();
        self.write_params_json(&mut json).unwrap();
        json
    }

    pub(in crate::lsp) fn write_params_json(&self, json: &mut impl fmt::Write) -> fmt::Result {
        write!(
            json,
            "{{\"position\":{{\"line\":{},\"character\":{}}},\"textDocument\":{{\"uri\":",
            self.position.line, self.position.character,
        )?;
        write_json_string(json, self.uri().encode_utf16())?;
        write!(
            json,
            "}},\"context\":{{\"triggerKind\":{}",
            self.trigger.kind()
        )?;
        if let Utf16CompletionTrigger::Character(unit) = self.trigger {
            json.write_str(",\"triggerCharacter\":")?;
            write_json_string(json, [unit])?;
        }
        json.write_str("}}")
    }

    /// Resolve the matching reply; `None` means LSP `null`. A list default
    /// takes precedence over the first item's range. Use the insert arm of
    /// an insert/replace range. All options share this range, even if a later
    /// item has a different edit range. Like the pin, use the columns on the
    /// request's stored line, ignoring the server's line numbers. Reject a
    /// reversed or out-of-document result instead of exposing a bad range.
    pub fn resolve(
        self,
        workspace: &Utf16DocumentWorkspace,
        reply: Option<Utf16ServerCompletionList>,
    ) -> Result<Option<Utf16CompletionList>, FeatureError> {
        source_file(&self.snapshot, workspace)?;
        let Some(reply) = reply else { return Ok(None) };
        let point = self.source_offset..self.source_offset;
        let request_range = match reply.items.first() {
            None => point,
            Some(first) => match reply
                .default_edit_range
                .or(first.text_edit.as_ref().map(|edit| edit.range))
            {
                None => self.word.unwrap_or(point),
                Some(range) => {
                    let line_start = self.source_offset - self.position.character as usize;
                    let range = range.insert_range();
                    let from = range.start.character as usize;
                    let to = range.end.character as usize;
                    if from > to || to > self.snapshot.synced.len() - line_start {
                        return Err(LspError::InvalidFormat("completion edit range").into());
                    }
                    line_start + from..line_start + to
                }
            },
        };
        let items = reply
            .items
            .into_iter()
            .map(|item| {
                let insert_text = [
                    item.text_edit.map(|edit| edit.new_text),
                    item.text_edit_text,
                    item.insert_text,
                ]
                .into_iter()
                .flatten()
                .find(|text| !text.is_empty())
                .unwrap_or_else(|| item.label.clone());
                Utf16CompletionItem {
                    filter_label: item
                        .filter_text
                        .filter(|text| !text.is_empty())
                        .unwrap_or_else(|| item.label.clone()),
                    display_label: item.label,
                    sort_text: item.sort_text.filter(|text| !text.is_empty()),
                    detail: item.detail.filter(|text| !text.is_empty()),
                    kind: item.kind,
                    documentation: item.documentation.filter(|doc| {
                        !matches!(doc, Utf16CompletionDocumentation::String(text) if text.is_empty())
                    }),
                    insert_text,
                    insert_text_format: item
                        .insert_text_format
                        .or(reply.default_insert_text_format)
                        .unwrap_or_default(),
                    commit_characters: item.commit_characters,
                    additional_text_edits: item.additional_text_edits,
                }
            })
            .collect::<Vec<_>>();
        let validity = (!reply.is_incomplete).then(|| {
            self.validity
                .map_or_else(|| Validity::from_items(&items), Validity::Configured)
        });
        Ok(Some(Utf16CompletionList {
            snapshot: self.snapshot,
            request_range,
            items,
            is_incomplete: reply.is_incomplete,
            commit_characters: reply.default_commit_characters,
            validity,
        }))
    }
}

/// A list bound to its source lifetime, not to a particular draft version.
/// The host owns replay, ranking, active selection, and request scheduling.
#[derive(Debug)]
pub struct Utf16CompletionList {
    snapshot: Utf16RequestSnapshot,
    request_range: UnitRange<usize>,
    items: Vec<Utf16CompletionItem>,
    pub is_incomplete: bool,
    /// Fallback commit keys for items without an override.
    pub commit_characters: Option<Vec<Vec<u16>>>,
    validity: Option<Validity>,
}

impl Utf16CompletionList {
    pub fn items(&self) -> &[Utf16CompletionItem] {
        &self.items
    }

    /// Test the current mapped filter range after typing or backward deletion.
    /// A complete list uses the captured rule, or ASCII word units with an
    /// optional literal non-word prefix sampled from the resolved insertions.
    /// An incomplete reply has no rule and returns `None`.
    ///
    /// Pass the range for this state, including the caret's edits at its
    /// boundaries. This does not map the range, check the caret or source
    /// lifetime, or decide whether to retain the list. An invalid range on a
    /// complete list returns an error.
    pub fn valid_for(
        &self,
        state: &EditorState,
        range: UnitRange<usize>,
    ) -> Result<Option<bool>, FeatureError> {
        let Some(validity) = &self.validity else {
            return Ok(None);
        };
        let text = state
            .slice_doc(range.clone())
            .map_err(|_| LspError::InvalidChangeSet)?;
        Ok(Some(validity.matches(&text, range, state)))
    }

    /// Test a raw key name against the selected item's keys, or the list
    /// default when the item has no override. Only exactly one UTF-16 unit can
    /// match. An empty override suppresses the default. Reject an invalid index.
    ///
    /// The host must check that the list is active and enabled, the selected
    /// item is current, and the key has eligible modifiers (no Meta; Control
    /// only with Alt on Windows). If eligible, use [`Self::prepare_insert`] or
    /// [`Self::prepare_insert_with_indent`], which also checks read-only and
    /// source lifetime. Native picks respect read-only even though the pinned
    /// keydown handler does not check it. Then route the original key as usual:
    /// a pick neither inserts nor consumes that key. There is no delay check.
    pub fn matches_commit_key(&self, item: usize, key: &[u16]) -> Result<bool, FeatureError> {
        let item = self.item_at(item)?;
        let keys = item
            .commit_characters
            .as_deref()
            .or(self.commit_characters.as_deref());
        Ok(key.len() == 1 && keys.is_some_and(|keys| keys.iter().any(|entry| entry == key)))
    }

    /// Map the shared range with the composed accepted changes (synced and
    /// pending), using the pin's before-start and after-end associations.
    /// This does not replay individual transactions; overlapping edits can
    /// map differently. The caller decides whether a result is still eligible.
    pub fn range(
        &self,
        workspace: &Utf16DocumentWorkspace,
    ) -> Result<UnitRange<usize>, FeatureError> {
        let file = source_file(&self.snapshot, workspace)?;
        Ok(self.mapped_range(&self.draft_changes(file)))
    }

    /// Prepare a pick using the stock default snippet indent of two spaces.
    /// See [`Self::prepare_insert_with_indent`] for a configured indent unit.
    pub fn prepare_insert<'a>(
        &self,
        workspace: &Utf16DocumentWorkspace,
        current: &'a EditorState,
        item: usize,
    ) -> Result<Option<PreparedTransaction<'a>>, FeatureError> {
        self.prepare_insert_with_indent(workspace, current, item, &[u16::from(b' '); 2])
    }

    /// Prepare a pick against the current accepted draft. The caller checks
    /// that the item is still eligible. For snippets, pass the current indent
    /// unit; it replaces each leading tab after a template line break. For
    /// plain text, use the current state's separator for all insertions.
    /// An explicit side-edit list uses the source's apply action. Resolve its
    /// positions on the request's stored lines. Skip invalid positions and
    /// touched ranges. Reject a reversed range with two valid endpoints before
    /// the touch check. Merge the remaining edits in input order with the
    /// primary insertion in one transaction. This action does not fall back
    /// to the filter label or add a picked-completion annotation.
    /// Snippets ignore side edits. Neither path runs commands.
    ///
    /// Return `None` for read-only state. The preparation runs editor hooks.
    /// Apply the result, honor its scroll request, and record only the accepted
    /// changes in the workspace.
    pub fn prepare_insert_with_indent<'a>(
        &self,
        workspace: &Utf16DocumentWorkspace,
        current: &'a EditorState,
        item: usize,
        indent_unit: &[u16],
    ) -> Result<Option<PreparedTransaction<'a>>, FeatureError> {
        let file = source_file(&self.snapshot, workspace)?;
        if current.text() != file.draft() {
            return Err(LspError::InvalidChangeSet.into());
        }
        let item = self.item_at(item)?;
        if current.read_only() {
            return Ok(None);
        }
        let mapping = self.draft_changes(file);
        let range = self.mapped_range(&mapping);
        let mut option = Completion::new(&item.filter_label);
        let kind = item
            .option_kind()
            .map(|kind| kind.encode_utf16().collect::<Vec<_>>());
        option.display_label = Some(&item.display_label);
        option.kind = kind.as_deref();
        option.sort_text = item.sort_text.as_deref();
        option.detail = item.detail.as_deref();
        if item.insert_text_format == InsertTextFormat::Snippet {
            let snippet = Arc::new(Snippet::parse_utf16(&snippet_template(&item.insert_text)));
            // The picked option carries a snippet action, not a string apply.
            option.snippet = Some(&snippet);
            let picked = item.picked(&option);
            return Ok(
                apply_snippet_completion(current, &snippet, range, indent_unit, &picked)
                    .map_err(|_| LspError::InvalidChangeSet)?,
            );
        }
        if let Some(edits) = &item.additional_text_edits {
            let base = insert_completion_text(current, range, &item.insert_text)
                .map_err(|_| LspError::InvalidChangeSet)?;
            let mut changes = Vec::with_capacity(edits.len());
            for edit in edits {
                let range = match unit_range(&self.snapshot.synced, edit.range) {
                    Ok(range) => range,
                    Err(LspError::InvalidPosition(_)) => continue,
                    Err(error) => return Err(error.into()),
                };
                if mapping.touches_range(range.clone()) != RangeTouch::None {
                    continue;
                }
                let from = mapping
                    .map_pos(range.start, Assoc::After, MapMode::Simple)
                    .ok_or(LspError::InvalidChangeSet)?;
                changes.push(ChangeSpec {
                    range: from..from + range.len(),
                    insert: TextInput::Units(&edit.new_text),
                });
            }
            // The pin dispatches two non-sequential specs. Both start at the
            // draft, and the state merge maps the base selection over side edits.
            return Ok(Some(
                current
                    .prepare_transaction(&[
                        base.as_spec(),
                        TransactionSpec {
                            changes: Some(TransactionChanges::Specs(&changes)),
                            ..TransactionSpec::default()
                        },
                    ])
                    .map_err(|_| LspError::InvalidChangeSet)?,
            ));
        }
        if item.insert_text != item.filter_label {
            option.insert = Some(&item.insert_text);
        }
        Ok(
            apply_picked_completion(current, range, &item.picked(&option))
                .map_err(|_| LspError::InvalidChangeSet)?,
        )
    }

    fn item_at(&self, index: usize) -> Result<&Utf16CompletionItem, LspError> {
        self.items
            .get(index)
            .ok_or(LspError::InvalidFormat("completion item index"))
    }

    fn draft_changes(&self, file: &Utf16WorkspaceFile) -> ChangeDesc {
        self.snapshot
            .draft_changes(file)
            .expect("completion source is still open")
    }

    fn mapped_range(&self, changes: &ChangeDesc) -> UnitRange<usize> {
        let map = |offset, assoc| {
            changes
                .map_pos(offset, assoc, MapMode::Simple)
                .expect("completion endpoint is in the request text")
        };
        map(self.request_range.start, Assoc::Before)..map(self.request_range.end, Assoc::After)
    }
}

impl Utf16CompletionItem {
    /// Return the stock icon type for a recognized LSP kind.
    pub fn option_kind(&self) -> Option<&'static str> {
        self.kind.and_then(option_kind)
    }

    fn picked(&self, option: &Completion<'_>) -> PickedCompletion {
        let mut picked = PickedCompletion::from(option);
        picked.commit_characters = self.commit_characters.clone();
        picked
    }
}

/// Match the pin's `lspToSnippet` replacement on code units. Consumed escapes
/// cannot start another match, and only ASCII digits extend a bare tab stop.
fn snippet_template(text: &[u16]) -> Vec<u16> {
    const BACKSLASH: u16 = b'\\' as u16;
    const DOLLAR: u16 = b'$' as u16;
    const OPEN: u16 = b'{' as u16;
    const CLOSE: u16 = b'}' as u16;
    let digit = |unit: &&u16| (u16::from(b'0')..=u16::from(b'9')).contains(unit);
    let mut template = Vec::with_capacity(text.len());
    let mut units = text.iter().peekable();
    while let Some(&unit) = units.next() {
        match unit {
            BACKSLASH => template.push(
                units
                    .next_if(|&&next| matches!(next, DOLLAR | CLOSE | BACKSLASH))
                    .copied()
                    .unwrap_or(unit),
            ),
            DOLLAR if units.peek().is_some_and(digit) => {
                template.extend([DOLLAR, OPEN]);
                while let Some(&next) = units.next_if(digit) {
                    template.push(next);
                }
                template.push(CLOSE);
            }
            _ => template.push(unit),
        }
    }
    template
}

fn source_file<'a>(
    snapshot: &Utf16RequestSnapshot,
    workspace: &'a Utf16DocumentWorkspace,
) -> Result<&'a Utf16WorkspaceFile, FeatureError> {
    workspace
        .file(snapshot.id())
        .ok_or_else(|| FeatureError::StaleResponse {
            uri: snapshot.id().uri().into(),
            requested: snapshot.version,
            current: workspace
                .file_by_uri(snapshot.id().uri())
                .map(Utf16WorkspaceFile::version),
        })
}
