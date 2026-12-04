//! Native protocol features based on `@codemirror/lsp-client` 6.3.1.
//! See `docs/licenses/codemirror-lsp-client.txt`.
//!
//! Send the workspace's sync notifications before the request. Use the current
//! RPC session or stdio transport to send the method and params. Match the RPC
//! ID before passing its result here. These helpers do not run a server or open
//! a URI. Server text and markup are data, not trusted display content.

use std::{collections::BTreeMap, fmt, ops::Range as ByteRange, sync::Arc, time::Duration};

use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    Assoc, ChangeDesc, MapMode, RangeTouch, Text,
    view::tooltips::{HoverOptions, HoverTooltip, Tooltip, hover_tooltip},
};

use super::{DocumentWorkspace, LspError, PositionIndex, Range, WorkspaceFile, WorkspaceMapping};

mod completion;
mod jump;
mod utf16_completion;
mod utf16_hover;
mod utf16_navigation;

pub use completion::{
    CompletionCommitPlan, CompletionEditMode, CompletionEditPlan, CompletionItem, CompletionList,
    CompletionSnippetPlan, CompletionTrigger, InsertTextFormat, completion_request,
    completion_valid_for,
};
pub use jump::{
    NavigationJump, jump_to_declaration, jump_to_definition, jump_to_implementation,
    jump_to_type_definition,
};
pub use utf16_completion::{
    Utf16CompletionDocumentation, Utf16CompletionEdit, Utf16CompletionEditRange,
    Utf16CompletionItem, Utf16CompletionList, Utf16CompletionRequest, Utf16CompletionTrigger,
    Utf16ServerCompletionItem, Utf16ServerCompletionList, completion_request_utf16,
    completion_valid_for_utf16,
};
pub use utf16_hover::{
    Utf16Documentation, Utf16Hover, Utf16HoverExchange, Utf16HoverPublication, Utf16HoverRequest,
    Utf16ServerHover, hover_exchange_utf16, hover_request_utf16, hover_tooltips_utf16,
};
pub use utf16_navigation::{
    Utf16NavigationDisplayJump, Utf16NavigationJump, Utf16NavigationKind, Utf16NavigationLocation,
    Utf16NavigationRange, Utf16NavigationRequest, navigation_request_utf16,
};

/// The feature could not use the request snapshot or response data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FeatureError {
    Protocol(LspError),
    UnsyncedDocument(String),
    /// The query or an edit range is no longer valid, or an open file closed.
    /// The two versions can be equal if the edits have not reached the server.
    StaleResponse {
        uri: String,
        requested: i32,
        current: Option<i32>,
    },
    Unsupported(&'static str),
}

impl fmt::Display for FeatureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Protocol(error) => error.fmt(f),
            Self::UnsyncedDocument(uri) => write!(f, "sync {uri:?} before requesting features"),
            Self::StaleResponse {
                uri,
                requested,
                current,
            } => write!(
                f,
                "stale LSP response for {uri:?} (request version {requested}, current {current:?})"
            ),
            Self::Unsupported(kind) => write!(f, "unsupported LSP feature data: {kind}"),
        }
    }
}

impl std::error::Error for FeatureError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Protocol(error) => Some(error),
            _ => None,
        }
    }
}

impl From<LspError> for FeatureError {
    fn from(error: LspError) -> Self {
        Self::Protocol(error)
    }
}

type Decoder<T> = fn(&RequestDocument, &DocumentWorkspace, &Value) -> Result<T, FeatureError>;

#[derive(Clone, Copy)]
pub(super) enum PositionLines {
    Protocol,
    AttachedText,
}

impl PositionLines {
    pub(super) fn for_file(self, file: &WorkspaceFile) -> Self {
        if file.editor_state().is_some() && file.synced().has_explicit_lines() {
            self
        } else {
            Self::Protocol
        }
    }

    pub(super) fn index(self, text: &Text) -> PositionIndex<'_> {
        match self {
            Self::Protocol => PositionIndex::new(text),
            Self::AttachedText => PositionIndex::from_logical_lines(text),
        }
    }
}

/// One prepared request. Keep this with its RPC ID until it resolves.
#[derive(Debug)]
pub struct FeatureRequest<T> {
    method: &'static str,
    capability: &'static str,
    pub(super) params: Value,
    pub(super) document: RequestDocument,
    decode: Decoder<T>,
}

impl<T> FeatureRequest<T> {
    pub fn method(&self) -> &'static str {
        self.method
    }

    pub fn params(&self) -> &Value {
        &self.params
    }

    pub fn version(&self) -> i32 {
        self.document.version
    }

    /// The key in the server's initialize result capabilities object.
    pub fn capability(&self) -> &'static str {
        self.capability
    }

    /// Decode a successful result with the matching request ID. Use the same
    /// workspace as at preparation time. Do not pass a canceled result here.
    /// A JSON `null` is an empty result. Discard stale responses; to get a
    /// fresh result, issue a new request against the current document.
    pub fn resolve(
        &self,
        workspace: &DocumentWorkspace,
        result: &Value,
    ) -> Result<Option<T>, FeatureError> {
        if result.is_null() {
            return Ok(None);
        }
        (self.decode)(&self.document, workspace, result).map(Some)
    }
}

#[derive(Clone)]
pub(super) struct RequestDocument {
    pub(super) uri: String,
    cursor: usize,
    version: i32,
    text: Text,
    position_lines: PositionLines,
    completion_word: Option<ByteRange<usize>>,
    completion_validity: Option<completion::ValidityPredicate>,
    pub(super) mapping: WorkspaceMapping,
    pub(super) targets: BTreeMap<String, TargetDocument>,
}

#[derive(Clone)]
pub(super) struct TargetDocument {
    pub(super) version: i32,
    text: Text,
    position_lines: PositionLines,
}

impl TargetDocument {
    pub(super) fn index(&self) -> PositionIndex<'_> {
        self.position_lines.index(&self.text)
    }
}

impl fmt::Debug for RequestDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestDocument")
            .field("uri", &self.uri)
            .field("cursor", &self.cursor)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl RequestDocument {
    pub(super) fn capture_targets(
        &mut self,
        workspace: &DocumentWorkspace,
        position_lines: PositionLines,
    ) {
        // Each target can use a different line geometry from the source.
        self.targets = workspace
            .files()
            .iter()
            .map(|file| {
                (
                    file.uri().into(),
                    TargetDocument {
                        version: file.version(),
                        text: file.synced().clone(),
                        position_lines: position_lines.for_file(file),
                    },
                )
            })
            .collect();
    }

    pub(super) fn changes(
        &self,
        workspace: &DocumentWorkspace,
    ) -> Result<ChangeDesc, FeatureError> {
        if workspace.file(&self.uri).is_none() || !self.mapping.belongs_to(workspace) {
            return Err(self.stale(workspace));
        }
        self.mapping
            .get_mapping(&self.uri)
            .ok_or_else(|| stale(workspace, &self.uri, self.version))
    }

    fn stale(&self, workspace: &DocumentWorkspace) -> FeatureError {
        stale(workspace, &self.uri, self.version)
    }
}

pub(super) fn stale(workspace: &DocumentWorkspace, uri: &str, requested: i32) -> FeatureError {
    FeatureError::StaleResponse {
        uri: uri.into(),
        requested,
        current: workspace.file(uri).map(|file| file.version()),
    }
}

pub(super) fn position_request<T>(
    workspace: &DocumentWorkspace,
    uri: &str,
    cursor: usize,
    method: &'static str,
    capability: &'static str,
    position_lines: PositionLines,
    decode: Decoder<T>,
) -> Result<FeatureRequest<T>, FeatureError> {
    let file = workspace
        .file(uri)
        .ok_or_else(|| LspError::MissingDocument(uri.into()))?;
    if file.has_pending_changes() {
        return Err(FeatureError::UnsyncedDocument(uri.into()));
    }
    let position_lines = position_lines.for_file(file);
    let position = position_lines.index(file.synced()).position(cursor)?;
    let params = json!({
        "textDocument": { "uri": uri },
        "position": { "line": position.line, "character": position.character },
    });
    let document = RequestDocument {
        uri: uri.into(),
        cursor,
        version: file.version(),
        text: file.synced().clone(),
        position_lines,
        completion_word: None,
        completion_validity: None,
        mapping: workspace.workspace_mapping(),
        targets: BTreeMap::new(),
    };
    Ok(FeatureRequest {
        method,
        capability,
        params,
        document,
        decode,
    })
}

/// Documentation supplied by the server. Do not interpret it as trusted HTML,
/// run code in it, open links, or load images based on these values.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Documentation {
    PlainText(String),
    Markdown(String),
    Code { language: String, value: String },
}

pub(super) fn documentation(value: &Value, hover: bool) -> Result<Documentation, LspError> {
    if let Some(text) = value.as_str() {
        return Ok(if hover {
            Documentation::Markdown(text.into())
        } else {
            Documentation::PlainText(text.into())
        });
    }
    let text = string_field(value, "value", "documentation")?.into();
    match value.get("kind").and_then(Value::as_str) {
        Some("plaintext") => Ok(Documentation::PlainText(text)),
        Some("markdown") => Ok(Documentation::Markdown(text)),
        None if hover && value.get("kind").is_none() => Ok(Documentation::Code {
            language: string_field(value, "language", "MarkedString")?.into(),
            value: text,
        }),
        _ => Err(LspError::InvalidFormat("MarkupContent.kind")),
    }
}

pub(super) fn string_field<'a>(
    value: &'a Value,
    field: &str,
    name: &'static str,
) -> Result<&'a str, LspError> {
    value
        .get(field)
        .and_then(Value::as_str)
        .ok_or(LspError::InvalidFormat(name))
}

/// Typed hover content and its range in UTF-8 bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hover {
    pub range: ByteRange<usize>,
    pub contents: Vec<Documentation>,
}

impl Hover {
    /// Project this accepted reply as an above-text hover section. Use it with
    /// the same document snapshot used to resolve the reply. The host renders
    /// `contents`; the section carries no markup or rendering callback.
    pub fn tooltip(&self) -> Tooltip {
        let mut tooltip = Tooltip::new(self.range.start);
        tooltip.end = Some(self.range.end);
        tooltip.above = true;
        tooltip
    }
}

/// Register an LSP hover source. A zero duration uses the default dwell time.
/// It closes an accepted hover on any document change, not a selection-only
/// update. The host runs the hover session, flushes sync, sends [`hover_request`],
/// and submits the section from the accepted result back to that session.
pub fn hover_tooltips(hover_time: Duration) -> HoverTooltip {
    hover_tooltip(HoverOptions {
        hide_on: Some(Arc::new(|update, _| !update.changes().is_empty())),
        hover_time,
        ..HoverOptions::default()
    })
}

/// Prepare a hover request for a synchronized document. For attached editors
/// with explicit text lines, use the stored line boundaries for the request and
/// reply without changing the synchronized text bytes. Otherwise use protocol
/// line endings. A missing or null hover range anchors the tooltip at the
/// requested position. A non-null reply is stale after any accepted source edit,
/// even if later edits restore the same text before sync. Closing the source or
/// disconnecting also invalidates it.
pub fn hover_request(
    workspace: &DocumentWorkspace,
    uri: &str,
    byte_offset: usize,
) -> Result<FeatureRequest<Hover>, FeatureError> {
    position_request(
        workspace,
        uri,
        byte_offset,
        "textDocument/hover",
        "hoverProvider",
        PositionLines::AttachedText,
        decode_hover,
    )
}

fn decode_hover(
    doc: &RequestDocument,
    workspace: &DocumentWorkspace,
    result: &Value,
) -> Result<Hover, FeatureError> {
    if !doc.mapping.belongs_to(workspace)
        || !doc.mapping.is_unedited(&doc.uri)
        || workspace.file(&doc.uri).map(|file| file.version()) != Some(doc.version)
    {
        return Err(doc.stale(workspace));
    }
    let range = match result.get("range") {
        None | Some(Value::Null) => doc.cursor..doc.cursor,
        Some(range) => byte_range(&doc.position_lines.index(&doc.text), range.try_into()?)?,
    };
    let contents = result
        .get("contents")
        .ok_or(LspError::InvalidFormat("Hover.contents"))?;
    let contents = match contents {
        Value::Array(items) => items.iter().map(|item| documentation(item, true)).collect(),
        item => documentation(item, true).map(|item| vec![item]),
    }?;
    Ok(Hover { range, contents })
}

/// A definition, declaration, type definition, or implementation location.
/// Treat `uri` as opaque server data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DefinitionTarget {
    pub uri: String,
    /// The server's original UTF-16 range.
    pub range: Range,
    /// The mapped byte range if this document was already in the workspace.
    /// This range applies to the draft at the time of response handling.
    pub byte_range: Option<ByteRange<usize>>,
}

/// Prepare a definition request for a synchronized document. Use stored line
/// boundaries for each attached document with explicit text lines. Otherwise
/// use protocol line endings. Map known target ranges through edits when they
/// and the source word remain untouched. Keep unknown targets in protocol
/// coordinates. Return locations in server order; the upstream command jumps
/// to the start of the first location.
/// Like upstream, this does not support `LocationLink`. The host checks the
/// server capability and decides whether to open a document or navigate.
pub fn definition_request(
    workspace: &DocumentWorkspace,
    uri: &str,
    byte_offset: usize,
) -> Result<FeatureRequest<Vec<DefinitionTarget>>, FeatureError> {
    navigation_request(workspace, uri, byte_offset, NavigationKind::Definition)
}

/// Like [`definition_request`], for `textDocument/declaration`.
pub fn declaration_request(
    workspace: &DocumentWorkspace,
    uri: &str,
    byte_offset: usize,
) -> Result<FeatureRequest<Vec<DefinitionTarget>>, FeatureError> {
    navigation_request(workspace, uri, byte_offset, NavigationKind::Declaration)
}

/// Like [`definition_request`], for `textDocument/typeDefinition`.
pub fn type_definition_request(
    workspace: &DocumentWorkspace,
    uri: &str,
    byte_offset: usize,
) -> Result<FeatureRequest<Vec<DefinitionTarget>>, FeatureError> {
    navigation_request(workspace, uri, byte_offset, NavigationKind::TypeDefinition)
}

/// Like [`definition_request`], for `textDocument/implementation`.
pub fn implementation_request(
    workspace: &DocumentWorkspace,
    uri: &str,
    byte_offset: usize,
) -> Result<FeatureRequest<Vec<DefinitionTarget>>, FeatureError> {
    navigation_request(workspace, uri, byte_offset, NavigationKind::Implementation)
}

#[derive(Clone, Copy)]
enum NavigationKind {
    Definition,
    Declaration,
    TypeDefinition,
    Implementation,
}

impl NavigationKind {
    fn protocol(self) -> (&'static str, &'static str) {
        match self {
            Self::Definition => ("textDocument/definition", "definitionProvider"),
            Self::Declaration => ("textDocument/declaration", "declarationProvider"),
            Self::TypeDefinition => ("textDocument/typeDefinition", "typeDefinitionProvider"),
            Self::Implementation => ("textDocument/implementation", "implementationProvider"),
        }
    }
}

fn navigation_request(
    workspace: &DocumentWorkspace,
    uri: &str,
    byte_offset: usize,
    kind: NavigationKind,
) -> Result<FeatureRequest<Vec<DefinitionTarget>>, FeatureError> {
    let (method, capability) = kind.protocol();
    let mut request = position_request(
        workspace,
        uri,
        byte_offset,
        method,
        capability,
        PositionLines::AttachedText,
        decode_navigation,
    )?;
    request
        .document
        .capture_targets(workspace, PositionLines::AttachedText);
    Ok(request)
}

fn check_navigation_source(
    doc: &RequestDocument,
    workspace: &DocumentWorkspace,
) -> Result<(), FeatureError> {
    let changes = doc.changes(workspace)?;
    if changes.touches_range(word_at(&doc.text, doc.cursor)) != RangeTouch::None {
        return Err(doc.stale(workspace));
    }
    Ok(())
}

fn decode_navigation(
    doc: &RequestDocument,
    workspace: &DocumentWorkspace,
    result: &Value,
) -> Result<Vec<DefinitionTarget>, FeatureError> {
    decode_navigation_targets(doc, workspace, result, true)
}

fn decode_navigation_targets(
    doc: &RequestDocument,
    workspace: &DocumentWorkspace,
    result: &Value,
    map_all: bool,
) -> Result<Vec<DefinitionTarget>, FeatureError> {
    check_navigation_source(doc, workspace)?;
    let items = result
        .as_array()
        .map_or(std::slice::from_ref(result), Vec::as_slice);
    let mut indices = BTreeMap::new();
    items
        .iter()
        .enumerate()
        .map(|(item_index, item)| {
            let uri = string_field(item, "uri", "Location.uri")?;
            let range: Range = item
                .get("range")
                .ok_or(LspError::InvalidFormat("Location.range"))?
                .try_into()?;
            check_order(range)?;
            let byte_range = if let Some(target) = doc.targets.get(uri) {
                let map = map_all || item_index == 0;
                let (index, changes) = indices.entry(uri).or_insert_with(|| {
                    let changes = map.then(|| doc.mapping.get_mapping(uri)).flatten();
                    (target.index(), changes)
                });
                if map {
                    let stale_target = || stale(workspace, uri, target.version);
                    let changes = changes.as_ref().ok_or_else(stale_target)?;
                    let bytes = byte_range(index, range)?;
                    Some(mapped_range(changes, bytes).ok_or_else(stale_target)?)
                } else {
                    // A jump only uses the first location. Validate the other
                    // ranges against the request snapshots, not the live drafts.
                    byte_range(index, range)?;
                    None
                }
            } else {
                None
            };
            Ok(DefinitionTarget {
                uri: uri.into(),
                range,
                byte_range,
            })
        })
        .collect()
}

pub(super) fn check_order(range: Range) -> Result<(), LspError> {
    let key = |pos: super::Position| (pos.line, pos.character);
    if key(range.start) > key(range.end) {
        return Err(LspError::ReversedRange(range));
    }
    Ok(())
}

pub(super) fn byte_range(
    index: &PositionIndex<'_>,
    range: Range,
) -> Result<ByteRange<usize>, LspError> {
    check_order(range)?;
    Ok(index.offset(range.start)?..index.offset(range.end)?)
}

pub(super) fn mapped_range(
    changes: &ChangeDesc,
    range: ByteRange<usize>,
) -> Option<ByteRange<usize>> {
    if changes.touches_range(range.clone()) != RangeTouch::None {
        return None;
    }
    let start = changes.map_pos(range.start, Assoc::After, MapMode::Simple)?;
    let end = changes.map_pos(range.end, Assoc::Before, MapMode::Simple)?;
    Some(start..end)
}

pub(super) fn word_at(text: &Text, cursor: usize) -> ByteRange<usize> {
    let (before, after) = text.as_str().split_at(cursor);
    let word = |part: &&str| part.chars().any(|ch| ch.is_alphanumeric() || ch == '_');
    let left = before
        .graphemes(true)
        .rev()
        .take_while(word)
        .map(str::len)
        .sum::<usize>();
    let right = after
        .graphemes(true)
        .take_while(word)
        .map(str::len)
        .sum::<usize>();
    cursor - left..cursor + right
}
