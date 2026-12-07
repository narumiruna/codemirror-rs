use super::*;
use crate::lsp::{Position, position::unit_offset};

/// A lossless workspace mapping. Keep it across syncs and accepted edits. Drop it
/// to release its mappings. An editor replacement does not close a host-owned file.
#[derive(Debug)]
pub struct Utf16WorkspaceMapping(HashMap<String, Utf16RequestSnapshot>);

impl Utf16DocumentWorkspace {
    /// Capture the synchronized documents, not their unsynchronized drafts.
    pub fn mapping(&self) -> Utf16WorkspaceMapping {
        Utf16WorkspaceMapping(self.capture_request_targets())
    }
}
impl Utf16WorkspaceMapping {
    /// Return no mapping for a foreign, absent, closed or reopened file.
    pub fn changes(&self, workspace: &Utf16DocumentWorkspace, uri: &str) -> Option<ChangeDesc> {
        let snapshot = self.0.get(uri)?;
        snapshot.draft_changes(workspace.file(snapshot.id())?)
    }
    /// Resolve the original stored line and map its offset through all accepted changes.
    pub fn map_position(
        &self,
        workspace: &Utf16DocumentWorkspace,
        uri: &str,
        position: Position,
        assoc: Assoc,
        mode: MapMode,
    ) -> Result<Option<usize>, LspError> {
        let Some(changes) = self.changes(workspace, uri) else {
            return Ok(None);
        };
        let at = unit_offset(&self.0[uri].synced, position)?;
        Ok(changes.map_pos(at, assoc, mode))
    }
}
