use std::{collections::HashMap, ops::Range as UnitRange, ptr};

use serde_json::{Value, json};

use crate::{
    Assoc, MapMode, Transaction,
    utf16::{ChangeSet, EditorSelection, EditorState, TransactionPlan},
};

use super::{FeatureError, NavigationKind, check_order};
use crate::lsp::{
    LspError, Range, Utf16DocumentId, Utf16DocumentWorkspace, Utf16WorkspaceFile,
    position::{unit_position, unit_range},
    utf16_workspace::Utf16RequestSnapshot,
};

/// Requests supported by lossless navigation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Utf16NavigationKind {
    Definition,
    Declaration,
    Implementation,
    TypeDefinition,
}

impl Utf16NavigationKind {
    fn protocol(self) -> (&'static str, &'static str) {
        match self {
            Self::Definition => NavigationKind::Definition,
            Self::Declaration => NavigationKind::Declaration,
            Self::Implementation => NavigationKind::Implementation,
            Self::TypeDefinition => NavigationKind::TypeDefinition,
        }
        .protocol()
    }
}

/// The same location in the synchronized text and the latest accepted draft.
/// Both ranges count UTF-16 units. A stored line break counts as one unit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16NavigationRange {
    pub source_range: UnitRange<usize>,
    pub draft_range: UnitRange<usize>,
}

/// A typed LSP `Location`. The URI is an opaque document key, not a path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16NavigationLocation {
    pub uri: String,
    pub range: Range,
}

/// In-memory request data with a synchronized source and open target snapshots.
#[derive(Debug)]
pub struct Utf16NavigationRequest {
    id: Utf16DocumentId,
    version: i32,
    source_offset: usize,
    kind: Utf16NavigationKind,
    params: Value,
    targets: HashMap<String, Utf16RequestSnapshot>,
}

/// Prepare a request at a UTF-16 unit offset on the synchronized document.
/// Use stored line boundaries, even when line content contains CR or LF.
/// An offset inside a surrogate pair is valid. Return `None` past EOF.
///
/// Flush pending changes in all open documents first. The caller checks server
/// capabilities, sends the request, and matches the response ID. This helper
/// does not send data.
pub fn navigation_request_utf16(
    workspace: &Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    source_offset: usize,
    kind: Utf16NavigationKind,
) -> Result<Option<Utf16NavigationRequest>, FeatureError> {
    let file = workspace
        .file(id)
        .ok_or_else(|| LspError::MissingDocument(id.uri().into()))?;
    if file.has_pending_changes() {
        return Err(FeatureError::UnsyncedDocument(id.uri().into()));
    }
    let Some(position) = unit_position(file.synced(), source_offset)? else {
        return Ok(None);
    };
    Ok(Some(Utf16NavigationRequest {
        id: id.clone(),
        version: file.version(),
        source_offset,
        kind,
        params: json!({
            "textDocument": {"uri": id.uri()},
            "position": {"line": position.line, "character": position.character},
        }),
        targets: workspace.capture_request_targets(),
    }))
}

impl Utf16NavigationRequest {
    pub fn method(&self) -> &'static str {
        self.kind.protocol().0
    }

    pub fn capability(&self) -> &'static str {
        self.kind.protocol().1
    }

    pub fn params(&self) -> &Value {
        &self.params
    }

    pub fn version(&self) -> i32 {
        self.version
    }

    /// The exact original request offset in UTF-16 units.
    pub fn source_offset(&self) -> usize {
        self.source_offset
    }

    /// Map one typed `Location` from the matching response. Return `None`
    /// for a different URI, without looking it up. The caller handles null,
    /// lists, and result selection. `LocationLink` is not supported.
    ///
    /// Require the original open lifetime and synchronized version. Reject
    /// invalid positions and reversed ranges before mapping. Map each end
    /// left through accepted pending changes, even when an edit touches the
    /// location or the query. This is the upstream `mapPosition` default;
    /// the upstream jump uses only the start. Use the result with this draft
    /// before further edits. No cursor movement or URI I/O is performed.
    pub fn resolve_location(
        &self,
        workspace: &Utf16DocumentWorkspace,
        uri: &str,
        range: Range,
    ) -> Result<Option<Utf16NavigationRange>, FeatureError> {
        if uri != self.id.uri() {
            return Ok(None);
        }
        let file = self.current_source(workspace)?;
        let source_range = unit_range(file.synced(), range)?;
        let map = |offset| {
            file.pending_desc()
                .map_pos(offset, Assoc::Before, MapMode::Simple)
                .expect("navigation endpoint is in the synchronized document")
        };
        let draft_range = map(source_range.start)..map(source_range.end);
        Ok(Some(Utf16NavigationRange {
            source_range,
            draft_range,
        }))
    }

    /// Plan a jump to the first location of the matching typed reply. Pass an
    /// empty slice for null or an empty list, and a one-item slice for a single
    /// location. `LocationLink` is not supported. Do not inspect later items.
    ///
    /// Require the same source lifetime and synchronized version. Only use a
    /// target that was open when the request was prepared. Return `None` if the
    /// first URI was not open; do not fall back to another location. Reject a
    /// closed or reopened target and check both endpoints in the request-time
    /// target text. The host chooses whether to display the target editor.
    pub fn resolve_jump<'a>(
        &'a self,
        workspace: &Utf16DocumentWorkspace,
        locations: &[Utf16NavigationLocation],
    ) -> Result<Option<Utf16NavigationJump<'a>>, FeatureError> {
        self.current_source(workspace)?;
        let Some(location) = locations.first() else {
            return Ok(None);
        };
        self.open_jump(workspace, location)
    }

    /// Like [`Self::resolve_jump`], but give the host the first URI even if
    /// it was not open at request time. The host authorizes and supplies the
    /// editor. If the host declines, do not fall back to another location.
    /// This method does not open, load, or display any URI.
    pub fn resolve_jump_for_display(
        &self,
        workspace: &Utf16DocumentWorkspace,
        locations: &[Utf16NavigationLocation],
    ) -> Result<Option<Utf16NavigationDisplayJump<'_>>, FeatureError> {
        self.current_source(workspace)?;
        let Some(location) = locations.first() else {
            return Ok(None);
        };
        let target = if let Some(jump) = self.open_jump(workspace, location)? {
            DisplayTarget::Open(jump)
        } else {
            check_order(location.range)?;
            DisplayTarget::Unopened(location.range)
        };
        Ok(Some(Utf16NavigationDisplayJump {
            request: self,
            uri: location.uri.clone(),
            target,
        }))
    }

    fn open_jump(
        &self,
        workspace: &Utf16DocumentWorkspace,
        location: &Utf16NavigationLocation,
    ) -> Result<Option<Utf16NavigationJump<'_>>, FeatureError> {
        let Some(target) = self.targets.get(&location.uri) else {
            return Ok(None);
        };
        current_target(workspace, target)?;
        let start = unit_range(&target.synced, location.range)?.start;
        Ok(Some(Utf16NavigationJump {
            request: self,
            target,
            start,
        }))
    }

    fn current_source<'a>(
        &self,
        workspace: &'a Utf16DocumentWorkspace,
    ) -> Result<&'a Utf16WorkspaceFile, FeatureError> {
        let file = workspace.file(&self.id);
        let current = file.map(Utf16WorkspaceFile::version);
        file.filter(|_| current == Some(self.version))
            .ok_or_else(|| FeatureError::StaleResponse {
                uri: self.id.uri().into(),
                requested: self.version,
                current,
            })
    }
}

/// A jump to one already-open UTF-16 document. It does not display an editor,
/// move focus, or read a URI.
#[derive(Debug)]
pub struct Utf16NavigationJump<'a> {
    request: &'a Utf16NavigationRequest,
    target: &'a Utf16RequestSnapshot,
    start: usize,
}

impl Utf16NavigationJump<'_> {
    /// The target's original open lifetime. Use this ID to find its editor.
    pub fn target(&self) -> &Utf16DocumentId {
        self.target.id()
    }

    /// Plan a collapsed selection and scroll in the supplied target editor.
    /// The editor ID and text must match the original target's live draft.
    /// Recheck the source. Map the start with left affinity through accepted
    /// target changes, including those synchronized since the request. Edits
    /// that touch the position still map. Apply before further edits.
    pub fn transaction(
        &self,
        workspace: &Utf16DocumentWorkspace,
        editor: &Utf16DocumentId,
        state: &EditorState,
    ) -> Result<TransactionPlan, FeatureError> {
        self.request.current_source(workspace)?;
        let file = current_target(workspace, self.target)?;
        if !workspace
            .file(editor)
            .is_some_and(|editor| ptr::eq(editor, file))
            || file.draft() != state.text()
        {
            return Err(stale_target(self.target, Some(file.version())));
        }
        let offset = self
            .target
            .draft_changes(file)
            .and_then(|changes| changes.map_pos(self.start, Assoc::Before, MapMode::Simple))
            .ok_or(LspError::InvalidChangeSet)?;
        Ok(jump_plan(state, offset))
    }
}

/// A jump that the host can authorize for a displayed UTF-16 editor.
/// It retains the request and never reads a URI or moves focus.
#[derive(Debug)]
pub struct Utf16NavigationDisplayJump<'a> {
    request: &'a Utf16NavigationRequest,
    uri: String,
    target: DisplayTarget<'a>,
}

#[derive(Debug)]
enum DisplayTarget<'a> {
    Open(Utf16NavigationJump<'a>),
    Unopened(Range),
}

impl Utf16NavigationDisplayJump<'_> {
    /// Use the opaque URI to identify an authorized editor, not as a file path.
    pub fn target_uri(&self) -> &str {
        &self.uri
    }

    /// Plan a selection and scroll in the supplied editor. Pass its open ID
    /// if the workspace tracks it, or `None` for an unattached editor. A
    /// different URI declines the jump. Recheck the source lifetime and version.
    ///
    /// For a target not open at request time, decline if the supplied ID or
    /// draft does not match the workspace. Use the current stored lines to
    /// check both endpoints, without remapping. For a previously open target,
    /// require the original ID and map accepted edits as in
    /// [`Utf16NavigationJump::transaction`].
    pub fn transaction(
        &self,
        workspace: &Utf16DocumentWorkspace,
        editor_uri: &str,
        editor_id: Option<&Utf16DocumentId>,
        state: &EditorState,
    ) -> Result<Option<TransactionPlan>, FeatureError> {
        if editor_uri != self.uri {
            return Ok(None);
        }
        if let DisplayTarget::Open(jump) = &self.target
            && let Some(id) = editor_id
        {
            return jump.transaction(workspace, id, state).map(Some);
        }
        self.request.current_source(workspace)?;
        let DisplayTarget::Unopened(range) = self.target else {
            return Ok(None);
        };
        match (workspace.file_by_uri(editor_uri), editor_id) {
            (None, None) => {}
            (Some(file), Some(id))
                if workspace.file(id).is_some_and(|bound| ptr::eq(bound, file))
                    && file.draft() == state.text() => {}
            _ => return Ok(None),
        }
        let offset = unit_range(state.text(), range)?.start;
        Ok(Some(jump_plan(state, offset)))
    }
}

fn jump_plan(state: &EditorState, offset: usize) -> TransactionPlan {
    let mut plan =
        TransactionPlan::new(ChangeSet::of(state.text().len(), []).expect("valid text length"));
    plan.selection = Some(EditorSelection::single(offset, offset));
    plan.scroll_into_view = true;
    plan.annotations
        .push(Transaction::user_event_annotation().of("select.definition".into()));
    plan
}

fn current_target<'a>(
    workspace: &'a Utf16DocumentWorkspace,
    target: &Utf16RequestSnapshot,
) -> Result<&'a Utf16WorkspaceFile, FeatureError> {
    workspace
        .file(target.id())
        .ok_or_else(|| stale_target(target, None))
}

fn stale_target(target: &Utf16RequestSnapshot, current: Option<i32>) -> FeatureError {
    FeatureError::StaleResponse {
        uri: target.id().uri().into(),
        requested: target.version,
        current,
    }
}
