use std::{
    collections::{HashMap, hash_map::Entry},
    ops::Range as UnitRange,
};

use serde_json::{Value, json};

use crate::{Assoc, MapMode, utf16::ChangeDesc};

use super::{CAPABILITY, METHOD, common_directory};
use crate::lsp::{
    LspError, Range, Utf16DocumentId, Utf16DocumentWorkspace, Utf16WorkspaceFile,
    features::{FeatureError, check_order},
    position::{unit_position, unit_range},
    utf16_workspace::Utf16RequestSnapshot,
};

mod panel;
pub use panel::{
    Utf16ReferencePanel, Utf16ReferencePanelKeyAction, close_reference_panel_utf16,
    get_reference_panel_utf16,
};

/// One typed LSP `Location`. The host decodes the reply and treats the URI
/// as opaque server data, not a path or a request to open a document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16ServerReference {
    pub uri: String,
    pub range: Range,
}

/// A reference in server order, with its original LSP range.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16ReferenceLocation {
    pub uri: String,
    pub range: Range,
    pub preview: Option<Utf16ReferencePreview>,
}

/// A preview in the latest draft at resolution time. Render the code units
/// as plain text. The reference may extend past its first line, but the
/// text fields only show that line, with the upstream 50/100-unit limits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16ReferencePreview {
    /// Unit offsets in the request-time synchronized text.
    pub source_range: UnitRange<usize>,
    /// Independently mapped unit offsets in the latest draft. The end can
    /// precede the start when a point straddles an insertion. Do not reuse
    /// these offsets after further edits.
    pub draft_range: UnitRange<usize>,
    /// URI suffix after the directory prefix common to the previewed files.
    pub file_name: String,
    /// Show a file header here. Nonadjacent groups can repeat a header.
    pub starts_file_group: bool,
    /// One-based stored line number of the mapped start.
    pub line_number: usize,
    pub before: Vec<u16>,
    pub matched: Vec<u16>,
    pub after: Vec<u16>,
}

/// A prepared Find References request and its request-time workspace mapping.
#[derive(Debug)]
pub struct Utf16ReferencesRequest {
    id: Utf16DocumentId,
    version: i32,
    source_offset: usize,
    params: Value,
    targets: HashMap<String, Utf16RequestSnapshot>,
}

/// Prepare Find References at the primary selection head, in UTF-16 units.
/// Use stored line boundaries and accept positions inside a surrogate pair.
/// Return `None` past EOF. Reject a source with unsynchronized edits. The
/// request always includes the declaration.
///
/// The host checks `referencesProvider`, synchronizes open documents before
/// preparing the request, sends the resulting events in order, and matches
/// the reply to the request ID. This helper does not send data.
pub fn references_request_utf16(
    workspace: &Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    source_offset: usize,
) -> Result<Option<Utf16ReferencesRequest>, FeatureError> {
    let file = workspace
        .file(id)
        .ok_or_else(|| LspError::MissingDocument(id.uri().into()))?;
    if file.has_pending_changes() {
        return Err(FeatureError::UnsyncedDocument(id.uri().into()));
    }
    let Some(position) = unit_position(file.synced(), source_offset)? else {
        return Ok(None);
    };
    Ok(Some(Utf16ReferencesRequest {
        id: id.clone(),
        version: file.version(),
        source_offset,
        params: json!({
            "textDocument": {"uri": id.uri()},
            "position": {"line": position.line, "character": position.character},
            "context": {"includeDeclaration": true},
        }),
        targets: workspace.capture_request_targets(),
    }))
}

impl Utf16ReferencesRequest {
    pub fn method(&self) -> &'static str {
        METHOD
    }

    pub fn capability(&self) -> &'static str {
        CAPABILITY
    }

    pub fn params(&self) -> &Value {
        &self.params
    }

    pub fn version(&self) -> i32 {
        self.version
    }

    pub fn source_offset(&self) -> usize {
        self.source_offset
    }

    /// Resolve the matching typed reply. `None` means LSP `null`. Keep all
    /// locations, including duplicates. A URI not open at preparation or
    /// closed at resolution has no preview and does not affect file headers.
    /// A reply with no previews supplies no new panel rows.
    ///
    /// Require the original source lifetime in the original workspace, even
    /// for null and empty replies. Reject a reopened target. Check coordinate
    /// limits and order for all ranges, and document bounds for previewed
    /// ranges. Map starting offsets after insertions and ending offsets
    /// before insertions across later syncs and pending changes. Never open,
    /// load, or display files, or install a panel.
    pub fn resolve(
        &self,
        workspace: &Utf16DocumentWorkspace,
        result: Option<&[Utf16ServerReference]>,
    ) -> Result<Option<Vec<Utf16ReferenceLocation>>, FeatureError> {
        if workspace.file(&self.id).is_none() {
            return Err(stale(workspace, self.id.uri(), self.version));
        }
        let Some(items) = result else { return Ok(None) };
        let prefix =
            common_directory(items.iter().map(|item| item.uri.as_str()).filter(|uri| {
                self.targets.contains_key(*uri) && workspace.file_by_uri(uri).is_some()
            }));
        let mut targets = HashMap::new();
        let mut previous_file = None;
        items
            .iter()
            .map(|item| {
                let uri = item.uri.as_str();
                let range = item.range;
                for pos in [range.start, range.end] {
                    if i32::try_from(pos.line.max(pos.character)).is_err() {
                        return Err(LspError::InvalidPosition(pos).into());
                    }
                }
                check_order(range)?;
                let target = match targets.entry(uri) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        let target = self.target(workspace, uri)?;
                        entry.insert(target)
                    }
                };
                let preview = if let Some(target) = target {
                    let starts_file_group = previous_file.replace(uri) != Some(uri);
                    Some(target.preview(range, &uri[prefix..], starts_file_group)?)
                } else {
                    None
                };
                Ok(Utf16ReferenceLocation {
                    uri: item.uri.clone(),
                    range,
                    preview,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    pub(crate) fn may_preview(&self, ws: &Utf16DocumentWorkspace, uri: &str) -> bool {
        self.targets
            .get(uri)
            .is_none_or(|s| ws.file(s.id()).is_some())
    }

    /// Bind a host-authorized preview to its live document. Do not substitute
    /// a reopened file for an existing request-time snapshot. For a new file,
    /// use its synchronized lines as the baseline for later panel activation.
    pub(crate) fn include_preview(
        &mut self,
        ws: &Utf16DocumentWorkspace,
        uri: &str,
        id: &Utf16DocumentId,
    ) -> bool {
        let Some(file) = ws.file(id).filter(|f| f.id().uri() == uri) else {
            return false;
        };
        match self.targets.entry(uri.to_owned()) {
            Entry::Occupied(snapshot) => snapshot.get().id().same_lifetime(file.id()),
            Entry::Vacant(slot) => {
                slot.insert(file.request_snapshot(file.id()));
                true
            }
        }
    }

    fn target<'a>(
        &'a self,
        workspace: &'a Utf16DocumentWorkspace,
        uri: &str,
    ) -> Result<Option<Target<'a>>, FeatureError> {
        let Some((snapshot, file)) = self.targets.get(uri).zip(workspace.file_by_uri(uri)) else {
            return Ok(None);
        };
        let changes = snapshot
            .draft_changes(file)
            .ok_or_else(|| stale(workspace, uri, snapshot.version))?;
        Ok(Some(Target {
            snapshot,
            file,
            changes,
        }))
    }
}

fn stale(workspace: &Utf16DocumentWorkspace, uri: &str, requested: i32) -> FeatureError {
    FeatureError::StaleResponse {
        uri: uri.into(),
        requested,
        current: workspace.file_by_uri(uri).map(Utf16WorkspaceFile::version),
    }
}

struct Target<'a> {
    snapshot: &'a Utf16RequestSnapshot,
    file: &'a Utf16WorkspaceFile,
    changes: ChangeDesc,
}

impl Target<'_> {
    fn preview(
        &self,
        range: Range,
        file_name: &str,
        starts_file_group: bool,
    ) -> Result<Utf16ReferencePreview, LspError> {
        let source_range = unit_range(&self.snapshot.synced, range)?;
        let map = |offset, assoc| {
            self.changes
                .map_pos(offset, assoc, MapMode::Simple)
                .expect("reference endpoint is in the synchronized document")
        };
        let start = map(source_range.start, Assoc::After);
        let end = map(source_range.end, Assoc::Before);
        let line = self
            .file
            .draft()
            .line_at(start)
            .expect("mapped start is in the draft");
        let from = start - line.range.start;
        let len = line.range.len();
        // JS String.slice counts a negative index back from the end. This
        // can happen when the endpoints straddle an inserted stored break.
        let to = if end < line.range.start {
            len.saturating_sub(line.range.start - end)
        } else {
            (end - line.range.start).min(len)
        };
        let units = |range| {
            line.text
                .iter_units(range)
                .expect("preview slice fits its line")
                .collect()
        };
        let before_start = from.saturating_sub(50);
        let after_end = (100 - (from - before_start)).min(len);
        Ok(Utf16ReferencePreview {
            source_range,
            draft_range: start..end,
            file_name: file_name.into(),
            starts_file_group,
            line_number: line.number,
            before: units(before_start..from),
            matched: units(from..to.max(from)),
            after: units(to..after_end.max(to)),
        })
    }
}
