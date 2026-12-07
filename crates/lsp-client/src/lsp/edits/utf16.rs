//! Resolve typed lossless LSP formatting edits without reading JSON strings.

use codemirror_state::{
    Assoc, MapMode, RangeTouch, Transaction,
    utf16::{Change, ChangeDesc, ChangeSet, EditorState, Text, TransactionPlan},
};
use serde_json::{Value, json};

use crate::lsp::{
    LspError, Range, Utf16DocumentId, Utf16DocumentWorkspace, features::FeatureError,
    position::unit_range, utf16_workspace::Utf16RequestSnapshot,
};

use super::FormattingOptions;

/// One protocol edit with exact UTF-16 insertion text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16TextEdit {
    pub range: Range,
    pub new_text: Vec<u16>,
}

/// A formatting request tied to one open UTF-16 document lifetime.
#[derive(Debug)]
pub struct Utf16FormattingRequest {
    params: Value,
    snapshot: Utf16RequestSnapshot,
}

/// Prepare a whole-document formatting request. Flush accepted changes
/// before calling this function. The host checks server capabilities,
/// supplies indentation options, sends the request, and matches the RPC ID.
pub fn formatting_request_utf16(
    workspace: &Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    options: FormattingOptions,
) -> Result<Utf16FormattingRequest, FeatureError> {
    if i32::try_from(options.tab_size).is_err() {
        return Err(LspError::InvalidFormat("FormattingOptions.tabSize").into());
    }
    let file = workspace
        .file(id)
        .ok_or_else(|| LspError::MissingDocument(id.uri().into()))?;
    if file.has_pending_changes() {
        return Err(FeatureError::UnsyncedDocument(id.uri().into()));
    }
    Ok(Utf16FormattingRequest {
        params: json!({
            "options": { "tabSize": options.tab_size, "insertSpaces": options.insert_spaces },
            "textDocument": { "uri": id.uri() },
        }),
        snapshot: file.request_snapshot(id),
    })
}

impl Utf16FormattingRequest {
    pub fn method(&self) -> &'static str {
        "textDocument/formatting"
    }

    pub fn capability(&self) -> &'static str {
        "documentFormattingProvider"
    }

    pub fn params(&self) -> &Value {
        &self.params
    }

    pub fn version(&self) -> i32 {
        self.snapshot.version
    }

    /// Map the reply twice, as `formatDocument` does, through synchronized
    /// and pending edits. A touched range cancels the batch. `None` means a
    /// null reply; an empty list still produces a transaction plan.
    /// `current` must match the open draft, including its stored breaks.
    /// Run the editor's transaction hooks before applying and recording edits.
    pub fn resolve(
        &self,
        workspace: &Utf16DocumentWorkspace,
        current: &EditorState,
        edits: Option<&[Utf16TextEdit]>,
    ) -> Result<Option<TransactionPlan>, FeatureError> {
        let Some(edits) = edits else {
            return Ok(None);
        };
        let id = self.snapshot.id();
        let file = workspace
            .file(id)
            .ok_or_else(|| FeatureError::StaleResponse {
                uri: id.uri().into(),
                requested: self.version(),
                current: workspace.file_by_uri(id.uri()).map(|file| file.version()),
            })?;
        if current.text() != file.draft() {
            return Err(LspError::InvalidChangeSet.into());
        }
        let mapping = self
            .snapshot
            .draft_changes(file)
            .expect("matching open document lifetime");
        Ok(plan_formatting(
            &self.snapshot.synced,
            current,
            &mapping,
            edits,
        )?)
    }
}

/// Plan a formatting reply in the pinned `formatDocument` map order.
/// Supply the request text and accepted changes from that text to `current`.
/// Map each server position once, check whether that range touches an edit,
/// then map it again. A touched range cancels the batch. Reject invalid
/// coordinates, overlapping edits, and a map that does not reproduce the
/// current document with the same stored line breaks.
///
/// Insert text with the current editor's line separator. Pass `plan.as_spec()`
/// to `current.prepare_transaction` to run hooks before applying it. The
/// caller owns request identity, workspace lifecycle, and JSON encoding or decoding.
pub fn formatting_edits_utf16(
    request: &Text,
    current: &EditorState,
    since_request: &ChangeSet,
    edits: &[Utf16TextEdit],
) -> Result<Option<TransactionPlan>, LspError> {
    let invalid = LspError::InvalidChangeSet;
    if since_request.apply(request).map_err(|_| invalid.clone())? != *current.text() {
        return Err(invalid);
    }
    plan_formatting(request, current, since_request.desc(), edits)
}

fn plan_formatting(
    request: &Text,
    current: &EditorState,
    mapping: &ChangeDesc,
    edits: &[Utf16TextEdit],
) -> Result<Option<TransactionPlan>, LspError> {
    let invalid = LspError::InvalidChangeSet;
    let map = |at, assoc| {
        mapping
            .map_pos(at, assoc, MapMode::Simple)
            .ok_or(invalid.clone())
    };
    let mut changes = Vec::with_capacity(edits.len());
    for edit in edits {
        let range = unit_range(request, edit.range)?;
        let from = map(range.start, Assoc::Before)?;
        let to = map(range.end, Assoc::Before)?;
        if mapping.touches_range(from..to) != RangeTouch::None {
            return Ok(None);
        }
        let range = map(from, Assoc::After)?..map(to, Assoc::Before)?;
        let insert = current
            .to_text(&edit.new_text)
            .map_err(|_| invalid.clone())?;
        changes.push(Change::new(range, insert));
    }
    changes.sort_by_key(|change| change.range.start);
    if changes
        .windows(2)
        .any(|pair| pair[0].range.end > pair[1].range.start)
    {
        return Err(LspError::OverlappingEdits);
    }
    let changes = ChangeSet::of(current.text().len(), changes).map_err(|_| invalid)?;
    let mut plan = TransactionPlan::new(changes);
    plan.annotations
        .push(Transaction::user_event_annotation().of("format".into()));
    Ok(Some(plan))
}
