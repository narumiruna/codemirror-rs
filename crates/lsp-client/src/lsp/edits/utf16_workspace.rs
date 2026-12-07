//! Plan typed text-only edits for open lossless drafts.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range as UnitRange,
    sync::Arc,
};

use crate::{
    Assoc, MapMode, RangeTouch,
    lsp::{
        LspError, Utf16DocumentId, Utf16DocumentWorkspace, Utf16WorkspaceFile,
        features::FeatureError, position::unit_range, utf16_workspace::Utf16RequestSnapshot,
    },
    utf16::{Change, ChangeSet, EditorState, Text},
};

use super::{Utf16TextEdit, workspace::check_version};

/// One `TextDocumentEdit` with exact UTF-16 insertion text. `None` represents
/// a null version. The host must reject annotated edits and resource operations
/// when admitting protocol data to these text-only types.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16TextDocumentEdit {
    pub uri: String,
    pub version: Option<i32>,
    pub edits: Vec<Utf16TextEdit>,
}

/// The two text-only forms of LSP `WorkspaceEdit`. URIs are opaque.
///
/// [`Self::from_json`] selects `documentChanges` when both wire forms are
/// present. Planning does not load files or perform resource operations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Utf16WorkspaceEdit {
    Changes(BTreeMap<String, Vec<Utf16TextEdit>>),
    DocumentChanges(Vec<Utf16TextDocumentEdit>),
}

impl Utf16WorkspaceEdit {
    /// Plan against the current synchronized text of each target. For a reply
    /// to an earlier request, use [`Utf16WorkspaceEditRequest`] instead.
    ///
    /// Every target must be open, even for an empty edit list. Reject repeated
    /// `documentChanges` URIs. Return all plans in batch order (`changes` in
    /// URI order), or an error and no plan. Versioned edits require the exact
    /// synchronized version and no pending edits. Map versionless edits once
    /// through accepted pending changes, and reject a range touched by them.
    /// This does not use the second mapping from [`super::formatting_edits_utf16`].
    ///
    /// The lookup only supplies existing editors for the given open lifetimes.
    /// Their text must match the workspace drafts, including stored line
    /// breaks. Positions use stored lines and count UTF-16 units, even inside
    /// a surrogate pair. Parse insertions with each editor's line separator.
    /// Reject overlapping ranges. At the same position, put insertions in
    /// input order and require a replacement to follow those insertions.
    /// Unlike stock rename, this validates the whole batch and never skips a
    /// missing target or dispatches an edit.
    pub fn plan<'a>(
        &self,
        workspace: &Utf16DocumentWorkspace,
        editor: impl FnMut(&Utf16DocumentId) -> Option<&'a EditorState>,
    ) -> Result<Utf16WorkspaceEditPlan, FeatureError> {
        self.plan_from(workspace, None, editor)
    }

    fn plan_from<'a>(
        &self,
        workspace: &Utf16DocumentWorkspace,
        request: Option<&Utf16WorkspaceEditRequest>,
        mut editor: impl FnMut(&Utf16DocumentId) -> Option<&'a EditorState>,
    ) -> Result<Utf16WorkspaceEditPlan, FeatureError> {
        let mut plan = |uri: &str, version, edits: &[Utf16TextEdit]| {
            let snapshot = request
                .map(|request| request.targets.get(uri).ok_or_else(|| missing(uri)))
                .transpose()?;
            let file = workspace.file_by_uri(uri).ok_or_else(|| match snapshot {
                Some(snapshot) => stale(uri, snapshot.version, None),
                None => missing(uri).into(),
            })?;
            let stale = || {
                stale(
                    uri,
                    snapshot.map_or(file.version(), |s| s.version),
                    Some(file),
                )
            };
            let (source, mapping) = if let Some(snapshot) = snapshot {
                let mapping = snapshot.draft_changes(file).ok_or_else(stale)?;
                check_version(uri, version, Some(snapshot.version))?;
                (&snapshot.synced, mapping)
            } else {
                (file.synced(), file.pending_desc().clone())
            };
            check_version(uri, version, Some(file.version()))?;
            if version.is_some() && file.has_pending_changes() {
                return Err(stale());
            }
            let state = editor(file.active_id()).ok_or_else(|| missing(uri))?;
            if state.text() != file.draft() {
                return Err(LspError::InvalidChangeSet.into());
            }
            let mut ranges = edits
                .iter()
                .map(|edit| Ok((unit_range(source, edit.range)?, &edit.new_text)))
                .collect::<Result<Vec<_>, LspError>>()?;
            ranges.sort_by_key(|(range, _)| range.start);
            if ranges
                .windows(2)
                .any(|pair| pair[0].0.end > pair[1].0.start)
            {
                return Err(LspError::OverlappingEdits.into());
            }
            let changes = ranges
                .into_iter()
                .map(|(range, units)| {
                    if mapping.touches_range(range.clone()) != RangeTouch::None {
                        return Err(stale());
                    }
                    let map = |pos| {
                        mapping
                            .map_pos(pos, Assoc::Before, MapMode::Simple)
                            .ok_or(LspError::InvalidChangeSet)
                    };
                    let insert = state
                        .to_text(units)
                        .map_err(|_| LspError::InvalidChangeSet)?;
                    Ok(Change::new(map(range.start)?..map(range.end)?, insert))
                })
                .collect::<Result<Vec<_>, FeatureError>>()?;
            let changes = ChangeSet::of(file.draft().len(), changes)
                .map_err(|_| LspError::InvalidChangeSet)?;
            Ok(Utf16DocumentChanges {
                id: file.active_id().clone(),
                version: file.version(),
                start: state.text().clone(),
                separator: state.config().line_separator().to_vec(),
                edit_guard: Arc::clone(file.edit_guard()),
                changes,
            })
        };
        let documents = match self {
            Self::Changes(changes) => changes
                .iter()
                .map(|(uri, edits)| plan(uri, None, edits))
                .collect::<Result<_, _>>()?,
            Self::DocumentChanges(batches) => {
                let mut seen = BTreeSet::new();
                for batch in batches {
                    if !seen.insert(&batch.uri) {
                        return Err(LspError::RepeatedDocument(batch.uri.clone()).into());
                    }
                }
                batches
                    .iter()
                    .map(|batch| plan(&batch.uri, batch.version, &batch.edits))
                    .collect::<Result<_, _>>()?
            }
        };
        Ok(Utf16WorkspaceEditPlan {
            origin: request.map(|request| (request.id.clone(), request.version)),
            documents,
        })
    }
}

/// Request-time synchronized snapshots and accepted change mappings for the
/// documents that were open. The host matches replies to this token.
#[derive(Debug)]
pub struct Utf16WorkspaceEditRequest {
    id: Utf16DocumentId,
    version: i32,
    targets: HashMap<String, Utf16RequestSnapshot>,
}

impl Utf16WorkspaceEditRequest {
    /// Capture just before issuing a request, after sync. The origin must be
    /// open and synchronized. This does not send anything. Drop the token when
    /// the request ends to release its mappings.
    pub fn capture(
        workspace: &Utf16DocumentWorkspace,
        origin: &Utf16DocumentId,
    ) -> Result<Self, FeatureError> {
        let file = workspace
            .file(origin)
            .ok_or_else(|| missing(origin.uri()))?;
        if file.has_pending_changes() {
            return Err(FeatureError::UnsyncedDocument(origin.uri().into()));
        }
        Ok(Self {
            id: origin.clone(),
            version: file.version(),
            targets: workspace.capture_request_targets(),
        })
    }

    pub(super) fn version(&self) -> i32 {
        self.version
    }

    pub(super) fn check_query(
        &self,
        workspace: &Utf16DocumentWorkspace,
        query: UnitRange<usize>,
    ) -> Result<(), FeatureError> {
        let uri = self.id.uri();
        let file = workspace
            .file(&self.id)
            .ok_or_else(|| stale(uri, self.version, workspace.file_by_uri(uri)))?;
        let mapping = self.targets[uri]
            .draft_changes(file)
            .expect("matching open document lifetime");
        if mapping.touches_range(query) != RangeTouch::None {
            return Err(stale(uri, self.version, Some(file)));
        }
        Ok(())
    }

    /// Plan a typed reply using the same workspace and open lifetimes as at
    /// capture. Check the origin even for an empty edit. Require a non-null
    /// version to match both the captured and current synchronized versions,
    /// with no pending edits. For versionless edits, use the original stored
    /// positions and map untouched ranges once through later syncs and pending
    /// changes. A range touching a change at either endpoint is stale.
    ///
    /// A generic workspace edit has no query-word check. The host handles a
    /// null reply and any request-specific validity rules. See
    /// [`Utf16WorkspaceEdit::plan`] for editor lookup and batch checks.
    pub fn resolve<'a>(
        &self,
        workspace: &Utf16DocumentWorkspace,
        edit: &Utf16WorkspaceEdit,
        editor: impl FnMut(&Utf16DocumentId) -> Option<&'a EditorState>,
    ) -> Result<Utf16WorkspaceEditPlan, FeatureError> {
        check_origin(workspace, &self.id, self.version)?;
        edit.plan_from(workspace, Some(self), editor)
    }
}

/// A checked batch. It has no editor or workspace side effects.
#[derive(Debug)]
pub struct Utf16WorkspaceEditPlan {
    origin: Option<(Utf16DocumentId, i32)>,
    documents: Vec<Utf16DocumentChanges>,
}

impl Utf16WorkspaceEditPlan {
    pub fn documents(&self) -> &[Utf16DocumentChanges] {
        &self.documents
    }

    /// Recheck the whole batch before applying any of it. Reject a closed or
    /// replaced lifetime, an intervening accepted edit or sync of a target,
    /// or an editor with different text or insertion separator. The host
    /// stages all editor transactions, runs hooks and policy checks, and
    /// applies the batch only if all of it is accepted. Record only accepted
    /// changes with the workspace. This check does not run editor hooks.
    pub fn validate<'a>(
        &self,
        workspace: &Utf16DocumentWorkspace,
        mut editor: impl FnMut(&Utf16DocumentId) -> Option<&'a EditorState>,
    ) -> Result<(), FeatureError> {
        if let Some((id, version)) = &self.origin {
            check_origin(workspace, id, *version)?;
        }
        for doc in &self.documents {
            let file = workspace.file(&doc.id).filter(|file| {
                file.version() == doc.version
                    && Arc::ptr_eq(file.edit_guard(), &doc.edit_guard)
                    && file.draft() == &doc.start
            });
            if file.is_none() {
                return Err(stale(
                    doc.id.uri(),
                    doc.version,
                    workspace.file_by_uri(doc.id.uri()),
                ));
            }
            let state = editor(&doc.id).ok_or_else(|| missing(doc.id.uri()))?;
            if state.text() != &doc.start || state.config().line_separator() != doc.separator {
                return Err(LspError::InvalidChangeSet.into());
            }
        }
        Ok(())
    }
}

/// Simultaneous UTF-16 changes for one original draft. Prepare an editor
/// transaction with these changes to run hooks before applying them.
#[derive(Debug)]
pub struct Utf16DocumentChanges {
    id: Utf16DocumentId,
    version: i32,
    start: Text,
    separator: Vec<u16>,
    edit_guard: Arc<()>,
    changes: ChangeSet,
}

impl Utf16DocumentChanges {
    pub fn id(&self) -> &Utf16DocumentId {
        &self.id
    }

    pub fn start(&self) -> &Text {
        &self.start
    }

    pub fn changes(&self) -> &ChangeSet {
        &self.changes
    }
}

fn check_origin(
    workspace: &Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    version: i32,
) -> Result<(), FeatureError> {
    if workspace.file(id).is_none() {
        return Err(stale(id.uri(), version, workspace.file_by_uri(id.uri())));
    }
    Ok(())
}

fn stale(uri: &str, version: i32, file: Option<&Utf16WorkspaceFile>) -> FeatureError {
    FeatureError::StaleResponse {
        uri: uri.into(),
        requested: version,
        current: file.map(Utf16WorkspaceFile::version),
    }
}

fn missing(uri: &str) -> LspError {
    LspError::MissingDocument(uri.into())
}
