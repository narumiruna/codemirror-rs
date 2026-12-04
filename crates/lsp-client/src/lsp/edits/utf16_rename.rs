use std::{fmt, ops::Range as UnitRange};

use crate::{
    lsp::{
        LspError, Position, Utf16DocumentId, Utf16DocumentWorkspace, features::FeatureError,
        position::unit_position,
    },
    utf16::{EditorState, write_json_string},
};

use super::{Utf16WorkspaceEdit, Utf16WorkspaceEditPlan, Utf16WorkspaceEditRequest};

/// Parameters for `textDocument/rename`. The name is exact UTF-16, not a
/// scalar string. The URI is an opaque document identifier.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16RenameParams {
    pub uri: String,
    pub position: Position,
    pub new_name: Vec<u16>,
}

impl Utf16RenameParams {
    /// Encode only the JSON params object, without an RPC envelope. Isolated
    /// surrogates become `\uXXXX` escapes. Keep this JSON as text: a
    /// scalar-only decoder such as `serde_json` cannot round-trip those names.
    pub fn to_json(&self) -> String {
        let mut json = String::new();
        self.write_json(&mut json).unwrap();
        json
    }

    pub(in crate::lsp) fn write_json(&self, out: &mut impl fmt::Write) -> fmt::Result {
        out.write_str("{\"newName\":")?;
        write_json_string(out, self.new_name.iter().copied())?;
        write!(
            out,
            ",\"position\":{{\"line\":{},\"character\":{}}},\"textDocument\":{{\"uri\":",
            self.position.line, self.position.character
        )?;
        write_json_string(out, self.uri.encode_utf16())?;
        out.write_str("}}")
    }
}

/// A prepared lossless rename and its request-time query and open targets.
#[derive(Debug)]
pub struct Utf16RenameRequest {
    params: Utf16RenameParams,
    query: UnitRange<usize>,
    workspace_edit: Utf16WorkspaceEditRequest,
}

/// Prepare a rename at the start of the configured word at `caret`, as in
/// `doRename` in `@codemirror/lsp-client` 6.3.1. The caret is a UTF-16 offset,
/// independent of the editor selection. Use stored lines, not CR or LF in
/// their content, for positions. Return `None` if the caret has no word or
/// is past EOF. The editor must match the origin's synchronized text,
/// including its stored line breaks.
///
/// The host synchronizes open documents before preparation, sends their
/// sync events before the rename request, checks `renameProvider`, and
/// matches the reply ID. This function does not send data, call
/// `prepareRename`, or apply edits.
pub fn rename_request_utf16(
    workspace: &Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    state: &EditorState,
    caret: usize,
    new_name: &[u16],
) -> Result<Option<Utf16RenameRequest>, FeatureError> {
    let file = workspace
        .file(id)
        .ok_or_else(|| LspError::MissingDocument(id.uri().into()))?;
    if file.has_pending_changes() {
        return Err(FeatureError::UnsyncedDocument(id.uri().into()));
    }
    if state.text() != file.synced() {
        return Err(LspError::InvalidChangeSet.into());
    }
    let Some(query) = state.word_range_at(caret) else {
        return Ok(None);
    };
    let position = unit_position(file.synced(), query.start)?.expect("word starts in the document");
    Ok(Some(Utf16RenameRequest {
        params: Utf16RenameParams {
            uri: id.uri().into(),
            position,
            new_name: new_name.into(),
        },
        query,
        workspace_edit: Utf16WorkspaceEditRequest::capture(workspace, id)?,
    }))
}

impl Utf16RenameRequest {
    pub fn method(&self) -> &'static str {
        "textDocument/rename"
    }

    pub fn capability(&self) -> &'static str {
        "renameProvider"
    }

    pub fn params(&self) -> &Utf16RenameParams {
        &self.params
    }

    pub fn version(&self) -> i32 {
        self.workspace_edit.version()
    }

    /// Plan the matching typed reply. A null reply gives no plan. For a
    /// non-null reply, reject a change that touches the original query word
    /// (including either endpoint), even if the reply omits the origin.
    /// Check composed changes through later syncs and pending edits.
    ///
    /// Unlike the pin, do not skip unknown targets or map touched edits.
    /// Use [`Utf16WorkspaceEditRequest::resolve`] to validate the whole batch
    /// before returning any plan. The host owns lossless reply decoding and
    /// application. If the query document changes after planning, resolve
    /// again before use.
    pub fn resolve<'a>(
        &self,
        workspace: &Utf16DocumentWorkspace,
        reply: Option<&Utf16WorkspaceEdit>,
        editor: impl FnMut(&Utf16DocumentId) -> Option<&'a EditorState>,
    ) -> Result<Option<Utf16WorkspaceEditPlan>, FeatureError> {
        let Some(edit) = reply else { return Ok(None) };
        self.workspace_edit
            .check_query(workspace, self.query.clone())?;
        self.workspace_edit
            .resolve(workspace, edit, editor)
            .map(Some)
    }
}
