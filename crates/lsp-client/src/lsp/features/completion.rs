use std::{
    ops::Range as ByteRange,
    sync::{Arc, LazyLock},
};

use serde_json::{Value, json};

use crate::{Assoc, Change, ChangeDesc, ChangeSet, EditorState, Extension, Facet, MapMode, Text};

use super::super::{Range, TextEdit};
use super::{
    DocumentWorkspace, Documentation, FeatureError, FeatureRequest, LspError, PositionIndex,
    PositionLines, RequestDocument, byte_range, documentation, mapped_range, position_request,
    string_field,
};

/// Why the host requests completions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompletionTrigger {
    Invoked,
    Character(char),
    Incomplete,
}

impl CompletionTrigger {
    /// Choose the automatic trigger from the scalar immediately before the
    /// caret. CodeMirror reads one UTF-16 code unit, so a supplementary
    /// character cannot match a configured trigger. Explicit requests use
    /// `Invoked`.
    pub fn automatic(character: char, server_capabilities: &Value) -> Option<Self> {
        if character.len_utf16() != 1 {
            return None;
        }
        let triggers = server_capabilities
            .get("completionProvider")
            .and_then(|provider| provider.get("triggerCharacters"))
            .and_then(Value::as_array);
        let mut buffer = [0; 4];
        let text: &str = character.encode_utf8(&mut buffer);
        if triggers.is_some_and(|values| values.iter().any(|value| value.as_str() == Some(text))) {
            Some(Self::Character(character))
        } else if character.is_ascii_alphabetic() || character == '_' {
            Some(Self::Invoked)
        } else {
            None
        }
    }

    fn params(self) -> Value {
        match self {
            Self::Invoked => json!({"triggerKind": 1}),
            Self::Character(character) => {
                json!({"triggerKind": 2, "triggerCharacter": character.to_string()})
            }
            Self::Incomplete => json!({"triggerKind": 3}),
        }
    }
}

pub(super) type ValidityPredicate = Arc<dyn Fn(&str) -> bool + Send + Sync>;

static COMPLETION_VALIDITY: LazyLock<Facet<ValidityPredicate, Option<ValidityPredicate>>> =
    LazyLock::new(|| {
        Facet::new(|inputs: &[&ValidityPredicate]| inputs.first().map(|&input| Arc::clone(input)))
    });

/// Set a custom filter rule for complete LSP results from an attached editor,
/// like CodeMirror's `serverCompletion({validFor})`. The predicate must test
/// the whole filter text without side effects. For example, pass
/// `|text| text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')`
/// to allow ASCII letters, digits, and hyphens.
///
/// The first rule in extension precedence order wins. Requests capture that
/// rule at preparation time. An incomplete list never has a reuse rule. This
/// extension does not register a completion source or start requests.
pub fn completion_valid_for(predicate: impl Fn(&str) -> bool + Send + Sync + 'static) -> Extension {
    COMPLETION_VALIDITY.of(Arc::new(predicate))
}

/// Prepare a completion request for a synchronized document. Use stored line
/// boundaries for an attached editor with explicit text lines. Otherwise use
/// protocol line endings. Rebase untouched reply ranges onto the current draft.
/// For a nonempty list with no default or first-item range, use the request
/// snapshot's word at the cursor. An attached editor supplies its word and
/// [`completion_valid_for`] rules at request time. A file opened without an
/// editor uses default rules. If there is no word or the list is empty, use
/// an empty range at the cursor. A touched filter range makes the reply stale.
pub fn completion_request(
    workspace: &DocumentWorkspace,
    uri: &str,
    byte_offset: usize,
    trigger: CompletionTrigger,
) -> Result<FeatureRequest<CompletionList>, FeatureError> {
    let mut request = position_request(
        workspace,
        uri,
        byte_offset,
        "textDocument/completion",
        "completionProvider",
        PositionLines::AttachedText,
        decode_completion,
    )?;
    let file = workspace.file(uri).expect("the request file is open");
    request.document.completion_word = match file.editor_state() {
        Some(state) => {
            request.document.completion_validity = state
                .context()
                .facet(&COMPLETION_VALIDITY)
                .expect("typed LSP completion validity facet")
                .as_ref()
                .clone();
            state.word_range_at(byte_offset)
        }
        None => EditorState::from_text(file.synced().clone()).word_range_at(byte_offset),
    };
    request.params["context"] = trigger.params();
    Ok(request)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InsertTextFormat {
    #[default]
    PlainText,
    Snippet,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompletionEditMode {
    Insert,
    Replace,
}

/// One completion item. Presentation metadata does not change how edits are
/// planned. No commands or resolve tokens are run or interpreted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompletionItem {
    /// The original label to display, even when the filter label differs.
    pub label: String,
    /// Nonempty text to match instead of the display label.
    pub filter_text: Option<String>,
    /// Nonempty text for sorting.
    pub sort_text: Option<String>,
    /// The original LSP kind. See [`Self::option_kind`] for the stock icon kind.
    pub kind: Option<u32>,
    /// Nonempty detail text.
    pub detail: Option<String>,
    /// An empty plain string is absent. Structured markup stays inert data.
    pub documentation: Option<Documentation>,
    /// Use the list's commit characters when this field is `None`.
    pub commit_characters: Option<Vec<String>>,
    /// Insertion text from an explicit edit field or a nonempty `insertText`.
    /// Otherwise use the original display label, not the filter label.
    pub insert_text: String,
    pub insert_text_format: InsertTextFormat,
    ranges: EditRanges,
    additional: Vec<ByteEdit>,
    invalid_additional_edits: usize,
}

impl CompletionItem {
    /// The label to match against the input. Use `label` for display.
    pub fn filter_label(&self) -> &str {
        self.filter_text
            .as_deref()
            .filter(|text| !text.is_empty())
            .unwrap_or(&self.label)
    }

    /// The option type used by CodeMirror's stock completion icon. An absent
    /// or unmapped LSP kind has no icon type.
    pub fn option_kind(&self) -> Option<&'static str> {
        self.kind.and_then(option_kind)
    }
}

pub(super) fn option_kind(kind: u32) -> Option<&'static str> {
    Some(match kind {
        1 => "text",
        2 => "method",
        3 => "function",
        4 | 7 | 22 => "class",
        5 | 10 => "property",
        6 => "variable",
        8 => "interface",
        9 => "namespace",
        11 | 14 => "keyword",
        12 | 13 | 16 | 20 | 21 => "constant",
        25 => "type",
        _ => return None,
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct EditRanges {
    insert: ByteRange<usize>,
    replace: ByteRange<usize>,
}

impl EditRanges {
    fn for_mode(&self, mode: CompletionEditMode) -> ByteRange<usize> {
        match mode {
            CompletionEditMode::Insert => self.insert.clone(),
            CompletionEditMode::Replace => self.replace.clone(),
        }
    }

    fn single(range: ByteRange<usize>) -> Self {
        Self {
            insert: range.clone(),
            replace: range,
        }
    }

    fn parse(value: &Value, index: &PositionIndex<'_>, cursor: usize) -> Result<Self, LspError> {
        let ranges =
            if let (Some(insert), Some(replace)) = (value.get("insert"), value.get("replace")) {
                let insert = completion_range(index, insert, cursor)?;
                let replace = completion_range(index, replace, cursor)?;
                if insert.start != replace.start || insert.end > replace.end {
                    return Err(LspError::InvalidFormat("completion insert/replace range"));
                }
                Self { insert, replace }
            } else {
                Self::single(completion_range(index, value, cursor)?)
            };
        Ok(ranges)
    }
}

fn completion_range(
    index: &PositionIndex<'_>,
    value: &Value,
    cursor: usize,
) -> Result<ByteRange<usize>, LspError> {
    let range: Range = value.try_into()?;
    let bytes = byte_range(index, range)?;
    if range.start.line != range.end.line || cursor < bytes.start || cursor > bytes.end {
        return Err(LspError::InvalidFormat("completion edit range"));
    }
    Ok(bytes)
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ByteEdit {
    range: ByteRange<usize>,
    text: String,
}

/// A completion array or list, with defaults from the server.
#[derive(Debug)]
pub struct CompletionList {
    /// The shared filter range in the draft at the time of response handling.
    /// Use [`Self::plan`] for the selected item's current edit range.
    pub range: ByteRange<usize>,
    pub is_incomplete: bool,
    pub commit_characters: Option<Vec<String>>,
    items: Vec<CompletionItem>,
    request_range: ByteRange<usize>,
    validity_prefixes: Vec<String>,
    document: RequestDocument,
}

#[derive(Clone, Copy)]
enum PrimaryRange {
    Exact(CompletionEditMode),
    Reused,
    Commit,
}

/// Edits for the current draft. Apply the batch only to that same draft.
#[derive(Debug, Eq, PartialEq)]
pub struct CompletionEditPlan {
    pub changes: ChangeSet,
    /// Edits with UTF-16 endpoints outside the request snapshot or reversed.
    pub invalid_additional_edits: usize,
    /// Edits skipped because the current draft has touched their ranges.
    pub stale_additional_edits: usize,
}

/// A template and its replacement range in the current draft. Use this only
/// with the draft and editor for which it was planned.
#[derive(Debug, Eq, PartialEq)]
pub struct CompletionSnippetPlan {
    pub range: ByteRange<usize>,
    /// A CodeMirror autocomplete snippet template, not raw LSP snippet text.
    pub template: String,
}

/// The item's edit to apply before the host handles the commit key.
#[derive(Debug, Eq, PartialEq)]
pub enum CompletionCommitPlan {
    Text(CompletionEditPlan),
    Snippet(CompletionSnippetPlan),
}

impl CompletionList {
    pub fn items(&self) -> &[CompletionItem] {
        &self.items
    }

    /// Test the current filter text against the request's reuse rule.
    /// A complete list uses [`completion_valid_for`] if configured. Otherwise,
    /// it accepts ASCII word characters with an optional literal prefix
    /// sampled from the results. An incomplete list returns `None`.
    ///
    /// This tests text only. It does not map an edited range, bypass the
    /// stale-range checks in [`Self::plan`], or select an item.
    pub fn valid_for(&self, text: &str) -> Option<bool> {
        if self.is_incomplete {
            return None;
        }
        if let Some(valid) = &self.document.completion_validity {
            return Some(valid(text));
        }
        let word = |text: &str| text.bytes().all(is_word_byte);
        Some(
            word(text)
                || self
                    .validity_prefixes
                    .iter()
                    .any(|prefix| text.strip_prefix(prefix).is_some_and(word)),
        )
    }

    /// Plan one item's edits. Recheck against edits made after the reply.
    /// A touched primary range makes the plan stale. As in the pinned client,
    /// omit additional edits with unusable positions or touched ranges.
    /// The skipped edit counts tell the host when the batch is incomplete.
    /// For an attached draft with stored line boundaries, parse all insertions
    /// with the editor's current line separator. Raw drafts and unattached
    /// documents keep the server's insertion bytes.
    /// Reject overlapping edits; do not execute commands or expand snippets.
    pub fn plan(
        &self,
        workspace: &DocumentWorkspace,
        item: usize,
        mode: CompletionEditMode,
    ) -> Result<CompletionEditPlan, FeatureError> {
        self.plan_with_range(workspace, item, PrimaryRange::Exact(mode))
    }

    /// Plan an explicit snippet insertion or replacement. Return `None` for a
    /// plain-text item. Rebase only an untouched range, as with [`Self::plan`].
    ///
    /// Pass the template and range to autocomplete's `Snippet` with the current
    /// editor state and indentation. The conversion handles bare `$n` tab stops
    /// and pinned escape rules, not a general LSP snippet grammar. As in the
    /// pinned client, this path skips additional text edits. It does not run
    /// commands, retain active completion lists, or install snippet state.
    pub fn plan_snippet(
        &self,
        workspace: &DocumentWorkspace,
        item: usize,
        mode: CompletionEditMode,
    ) -> Result<Option<CompletionSnippetPlan>, FeatureError> {
        self.plan_snippet_with_range(workspace, item, PrimaryRange::Exact(mode))
    }

    /// Plan a snippet from a complete list that the host has kept active after
    /// typing or backspace. Use the same filter and range checks as
    /// [`Self::plan_reused_insert`]. Return `None` for a plain-text item.
    /// Apply to the current draft with autocomplete's `Snippet` as for
    /// [`Self::plan_snippet`]. This plan does not include additional text edits.
    pub fn plan_reused_snippet(
        &self,
        workspace: &DocumentWorkspace,
        item: usize,
    ) -> Result<Option<CompletionSnippetPlan>, FeatureError> {
        self.plan_snippet_with_range(workspace, item, PrimaryRange::Reused)
    }

    fn plan_snippet_with_range(
        &self,
        workspace: &DocumentWorkspace,
        item: usize,
        primary: PrimaryRange,
    ) -> Result<Option<CompletionSnippetPlan>, FeatureError> {
        let item = self.item_at(item)?;
        let doc = &self.document;
        let changes = doc.changes(workspace)?;
        if item.insert_text_format != InsertTextFormat::Snippet {
            return Ok(None);
        }
        let draft = workspace
            .file(&doc.uri)
            .ok_or_else(|| doc.stale(workspace))?
            .draft();
        let index = doc.position_lines.index(draft);
        let range = self
            .primary_range(item, &changes, draft, &index, primary)
            .ok_or_else(|| doc.stale(workspace))?;
        Ok(Some(CompletionSnippetPlan {
            range,
            template: snippet_template(&item.insert_text),
        }))
    }

    /// Plan insertion from a complete list that the host has kept active after
    /// edits such as typing or backspace. Include edits at both filter range
    /// boundaries and test the mapped text with [`Self::valid_for`]. The item
    /// must use the shared insert range. An invalid filter, a deleted boundary,
    /// or an incomplete list is stale. As in [`Self::plan`], skip touched
    /// additional edits and use the current line policy for insertions.
    ///
    /// The host must confirm that the list is still active for its editor and
    /// apply the plan only to the current draft. This method does not track the
    /// selection or accept replace-mode edits. For snippets, use
    /// [`Self::plan_reused_snippet`].
    pub fn plan_reused_insert(
        &self,
        workspace: &DocumentWorkspace,
        item: usize,
    ) -> Result<CompletionEditPlan, FeatureError> {
        self.plan_with_range(workspace, item, PrimaryRange::Reused)
    }

    /// Plan acceptance of a selected item before the host handles a typed key.
    /// Return `None` unless the key is one UTF-16 unit and the item or list
    /// declares it. An item's list replaces the default, even if it is empty.
    ///
    /// Only use this for an active selection in a writable editor and a key
    /// that the host has classified as text input, not a shortcut. Apply
    /// the result to the same draft, then handle the key as usual. This
    /// method does not insert or consume the key, change the selection, or
    /// install snippet state.
    ///
    /// Like the stock picker, replace the list's shared filter range, not the
    /// item's own insert or replace range. An untouched range can be used
    /// immediately, even for an incomplete list. If it changed, test the
    /// mapped boundaries and text with the complete list's reuse rule. Text
    /// edits use [`Self::plan`]'s side-edit checks. A snippet returns a template
    /// as in [`Self::plan_snippet`], without side edits.
    pub fn plan_commit(
        &self,
        workspace: &DocumentWorkspace,
        item: usize,
        key: &str,
    ) -> Result<Option<CompletionCommitPlan>, FeatureError> {
        let selected = self.item_at(item)?;
        let characters = selected
            .commit_characters
            .as_ref()
            .or(self.commit_characters.as_ref());
        if key.encode_utf16().take(2).count() != 1
            || !characters.is_some_and(|characters| characters.iter().any(|value| value == key))
        {
            return Ok(None);
        }
        match selected.insert_text_format {
            InsertTextFormat::PlainText => self
                .plan_with_range(workspace, item, PrimaryRange::Commit)
                .map(|plan| Some(CompletionCommitPlan::Text(plan))),
            InsertTextFormat::Snippet => self
                .plan_snippet_with_range(workspace, item, PrimaryRange::Commit)
                .map(|plan| plan.map(CompletionCommitPlan::Snippet)),
        }
    }

    fn item_at(&self, index: usize) -> Result<&CompletionItem, LspError> {
        self.items
            .get(index)
            .ok_or(LspError::InvalidFormat("completion item index"))
    }

    fn plan_with_range(
        &self,
        workspace: &DocumentWorkspace,
        item: usize,
        primary: PrimaryRange,
    ) -> Result<CompletionEditPlan, FeatureError> {
        let item = self.item_at(item)?;
        let doc = &self.document;
        let changes = doc.changes(workspace)?;
        let file = workspace
            .file(&doc.uri)
            .ok_or_else(|| doc.stale(workspace))?;
        let draft = file.draft();
        let index = doc.position_lines.index(draft);
        let primary = self
            .primary_range(item, &changes, draft, &index, primary)
            .ok_or_else(|| doc.stale(workspace))?;
        if item.insert_text_format == InsertTextFormat::Snippet {
            return Err(FeatureError::Unsupported("completion snippet expansion"));
        }
        let mut edits = vec![ByteEdit {
            range: primary,
            text: item.insert_text.clone(),
        }];
        let mut stale_additional_edits = 0;
        for edit in &item.additional {
            if let Some(range) = map_edit_range(&changes, &index, edit.range.clone()) {
                edits.push(ByteEdit {
                    range,
                    text: edit.text.clone(),
                });
            } else {
                stale_additional_edits += 1;
            }
        }
        edits.sort_by_key(|edit| (edit.range.start, edit.range.end));
        if edits.windows(2).any(|pair| {
            let left = &pair[0].range;
            let right = &pair[1].range;
            left.end > right.start || left.is_empty() && left == right
        }) {
            return Err(LspError::OverlappingEdits.into());
        }
        let editor = file
            .editor_state()
            .filter(|state| state.text().has_explicit_lines());
        let changes = ChangeSet::new(
            edits
                .into_iter()
                .map(|edit| match editor {
                    Some(state) => Change::from_text(edit.range, state.to_text(&edit.text)),
                    None => Change::new(edit.range, edit.text),
                })
                .collect(),
        )
        .map_err(|_| LspError::InvalidChangeSet)?;
        changes
            .check(draft)
            .map_err(|_| LspError::InvalidChangeSet)?;
        Ok(CompletionEditPlan {
            changes,
            invalid_additional_edits: item.invalid_additional_edits,
            stale_additional_edits,
        })
    }

    fn primary_range(
        &self,
        item: &CompletionItem,
        changes: &ChangeDesc,
        draft: &Text,
        index: &PositionIndex<'_>,
        primary: PrimaryRange,
    ) -> Option<ByteRange<usize>> {
        if let PrimaryRange::Exact(mode) = primary {
            return map_edit_range(changes, index, item.ranges.for_mode(mode));
        }
        if matches!(primary, PrimaryRange::Reused) && item.ranges.insert != self.request_range {
            return None;
        }
        if matches!(primary, PrimaryRange::Commit)
            && let Some(range) = map_edit_range(changes, index, self.request_range.clone())
        {
            return Some(range);
        }
        let start = changes.map_pos(self.request_range.start, Assoc::Before, MapMode::TrackDel)?;
        let end = changes.map_pos(self.request_range.end, Assoc::After, MapMode::TrackDel)?;
        if index.position(start).ok()?.line != index.position(end).ok()?.line {
            return None;
        }
        let range = start..end;
        (self.valid_for(draft.slice(range.clone())?) == Some(true)).then_some(range)
    }
}

fn map_edit_range(
    changes: &ChangeDesc,
    index: &PositionIndex<'_>,
    range: ByteRange<usize>,
) -> Option<ByteRange<usize>> {
    let bytes = mapped_range(changes, range)?;
    index.position(bytes.start).ok()?;
    index.position(bytes.end).ok()?;
    Some(bytes)
}

/// Match the pinned `lspToSnippet` conversion in one pass. Do not process
/// an escaped dollar as the start of a tab stop.
fn snippet_template(text: &str) -> String {
    let mut template = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => template.push(
                chars
                    .next_if(|next| matches!(next, '$' | '}' | '\\'))
                    .unwrap_or(ch),
            ),
            '$' if chars.peek().is_some_and(char::is_ascii_digit) => {
                template.push_str("${");
                while let Some(digit) = chars.next_if(char::is_ascii_digit) {
                    template.push(digit);
                }
                template.push('}');
            }
            _ => template.push(ch),
        }
    }
    template
}

fn decode_completion(
    doc: &RequestDocument,
    workspace: &DocumentWorkspace,
    result: &Value,
) -> Result<CompletionList, FeatureError> {
    let changes = doc.changes(workspace)?;
    let (items, is_incomplete, defaults) = if let Some(items) = result.as_array() {
        (items, false, None)
    } else {
        let items = result
            .get("items")
            .and_then(Value::as_array)
            .ok_or(LspError::InvalidFormat("CompletionList.items"))?;
        let is_incomplete = result
            .get("isIncomplete")
            .and_then(Value::as_bool)
            .ok_or(LspError::InvalidFormat("CompletionList.isIncomplete"))?;
        let defaults = result.get("itemDefaults");
        if defaults.is_some_and(|defaults| !defaults.is_object()) {
            return Err(LspError::InvalidFormat("CompletionList.itemDefaults").into());
        }
        (items, is_incomplete, defaults)
    };
    let index = doc.position_lines.index(&doc.text);
    let default_ranges = defaults
        .and_then(|defaults| defaults.get("editRange"))
        .map(|range| EditRanges::parse(range, &index, doc.cursor))
        .transpose()?;
    let default_format =
        format(defaults.and_then(|defaults| defaults.get("insertTextFormat")))?.unwrap_or_default();
    let commit_characters =
        characters(defaults.and_then(|defaults| defaults.get("commitCharacters")))?;
    let fallback = items
        .first()
        .map(|first| {
            if let Some(ranges) = &default_ranges {
                Ok(ranges.clone())
            } else {
                item_ranges(first, &index, doc.cursor).map(|ranges| {
                    ranges.unwrap_or_else(|| {
                        let range = doc
                            .completion_word
                            .clone()
                            .unwrap_or(doc.cursor..doc.cursor);
                        EditRanges::single(range)
                    })
                })
            }
        })
        .transpose()?
        .unwrap_or_else(|| EditRanges::single(doc.cursor..doc.cursor));
    let range =
        mapped_range(&changes, fallback.insert.clone()).ok_or_else(|| doc.stale(workspace))?;
    let decoded_items = items
        .iter()
        .map(|item| decode_item(item, &index, doc.cursor, &fallback, default_format))
        .collect::<Result<Vec<_>, _>>()?;
    let validity_prefixes = if is_incomplete || doc.completion_validity.is_some() {
        Vec::new()
    } else {
        collect_validity_prefixes(items)
    };
    Ok(CompletionList {
        range,
        is_incomplete,
        commit_characters,
        items: decoded_items,
        request_range: fallback.insert,
        validity_prefixes,
        document: doc.clone(),
    })
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn collect_validity_prefixes(items: &[Value]) -> Vec<String> {
    let mut prefixes = Vec::new();
    for item in items.iter().step_by(items.len().div_ceil(50).max(1)) {
        // Upstream uses the first nonempty insertion field for its reuse rule.
        // Keep empty explicit edits intact in the separate edit planner.
        let text = [
            item.get("textEdit").and_then(|edit| edit.get("newText")),
            item.get("textEditText"),
            item.get("insertText"),
            item.get("label"),
        ]
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|text| !text.is_empty())
        .unwrap_or_default();
        let end = text.bytes().position(is_word_byte).unwrap_or(text.len());
        let prefix = &text[..end];
        if !prefix.is_empty() && !prefixes.iter().any(|existing| existing == prefix) {
            prefixes.push(prefix.to_owned());
        }
    }
    prefixes
}

fn item_ranges(
    item: &Value,
    index: &PositionIndex<'_>,
    cursor: usize,
) -> Result<Option<EditRanges>, LspError> {
    item.get("textEdit")
        .map(|edit| EditRanges::parse(edit.get("range").unwrap_or(edit), index, cursor))
        .transpose()
}

fn decode_item(
    item: &Value,
    index: &PositionIndex<'_>,
    cursor: usize,
    fallback: &EditRanges,
    default_format: InsertTextFormat,
) -> Result<CompletionItem, LspError> {
    let label = string_field(item, "label", "CompletionItem.label")?;
    let field = |key| {
        item.get(key)
            .map(|value| {
                value
                    .as_str()
                    .ok_or(LspError::InvalidFormat("CompletionItem string"))
            })
            .transpose()
    };
    let edit_text = item
        .get("textEdit")
        .map(|edit| string_field(edit, "newText", "CompletionItem.textEdit.newText"))
        .transpose()?;
    // Skip empty optional text fields, but keep an explicit empty edit.
    let insert_text = edit_text
        .or(field("textEditText")?.filter(|text| !text.is_empty()))
        .or(field("insertText")?.filter(|text| !text.is_empty()))
        .unwrap_or(label);
    let kind = item
        .get("kind")
        .map(|kind| {
            kind.as_u64()
                .filter(|&number| number <= i32::MAX as u64)
                .map(|number| number as u32)
                .ok_or(LspError::InvalidFormat("CompletionItem.kind"))
        })
        .transpose()?;
    let mut additional = Vec::new();
    let mut invalid_additional_edits = 0;
    if let Some(edits) = item.get("additionalTextEdits") {
        for edit in edits.as_array().ok_or(LspError::InvalidFormat(
            "CompletionItem.additionalTextEdits",
        ))? {
            let edit = TextEdit::try_from(edit)?;
            match byte_range(index, edit.range) {
                Ok(range) => additional.push(ByteEdit {
                    range,
                    text: edit.new_text,
                }),
                Err(LspError::InvalidPosition(_) | LspError::ReversedRange(_)) => {
                    invalid_additional_edits += 1
                }
                Err(error) => return Err(error),
            }
        }
    }
    let metadata = |key| field(key).map(|text| text.filter(|s| !s.is_empty()).map(str::to_owned));
    Ok(CompletionItem {
        label: label.into(),
        filter_text: metadata("filterText")?,
        sort_text: metadata("sortText")?,
        kind,
        detail: metadata("detail")?,
        documentation: item
            .get("documentation")
            .filter(|value| value.as_str() != Some(""))
            .map(|value| documentation(value, false))
            .transpose()?,
        commit_characters: characters(item.get("commitCharacters"))?,
        insert_text: insert_text.into(),
        insert_text_format: format(item.get("insertTextFormat"))?.unwrap_or(default_format),
        ranges: item_ranges(item, index, cursor)?.unwrap_or_else(|| fallback.clone()),
        additional,
        invalid_additional_edits,
    })
}

fn format(value: Option<&Value>) -> Result<Option<InsertTextFormat>, LspError> {
    value
        .map(|value| match value.as_u64() {
            Some(1) => Ok(InsertTextFormat::PlainText),
            Some(2) => Ok(InsertTextFormat::Snippet),
            _ => Err(LspError::InvalidFormat("completion insertTextFormat")),
        })
        .transpose()
}

fn characters(value: Option<&Value>) -> Result<Option<Vec<String>>, LspError> {
    let invalid = LspError::InvalidFormat("completion commitCharacters");
    value
        .map(|value| {
            value
                .as_array()
                .ok_or_else(|| invalid.clone())?
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| invalid.clone())
                })
                .collect()
        })
        .transpose()
}
