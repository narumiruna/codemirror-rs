use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use crate::{
    Assoc, MapMode,
    utf16::{ChangeDesc, ChangeSet, EditorState, Text, TransactionPlan, write_json_string},
    view::utf16::ViewUpdate,
};

use super::{
    LspError, SyncKind, Utf16ContentChange, Utf16TextEdit,
    anchors::{AnchorKind, DraftAnchors},
    content_changes_utf16,
    diagnostics::SYNC_DELAY,
    formatting_edits_utf16,
};

mod mapping;
pub use mapping::Utf16WorkspaceMapping;

/// Identifies one open lifetime in one workspace, not just a URI.
#[derive(Clone, Debug)]
pub struct Utf16DocumentId(Arc<str>);

impl Utf16DocumentId {
    /// Check that a retained UI action belongs to this exact open document,
    /// not a different editor subsequently attached at the same URI.
    pub fn same_lifetime(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn uri(&self) -> &str {
        &self.0
    }
}

/// A one-shot host timer for lossless diagnostics synchronization.
/// It does not start a timer or send a notification.
#[derive(Debug)]
pub struct Utf16DiagnosticsSyncTimer {
    document: Utf16DocumentId,
    edit: Weak<()>,
}

impl Utf16DiagnosticsSyncTimer {
    /// Wait this long after the accepted edit before calling [`Self::fire`].
    pub fn delay(&self) -> Duration {
        SYNC_DELAY
    }

    /// At the deadline, return whether to synchronize the whole workspace.
    /// A later edit to this document or the end of its open lifetime cancels
    /// the request. A manual sync or an edit to another document does not.
    pub fn fire(self, workspace: &Utf16DocumentWorkspace) -> bool {
        workspace
            .file(&self.document)
            .and_then(|file| file.pending_diagnostics_sync.as_ref())
            .is_some_and(|pending| Weak::ptr_eq(&self.edit, &Arc::downgrade(pending)))
    }
}

/// An LSP document notification before JSON encoding. Text payloads keep
/// their original code units and emit LF for each stored line break.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Utf16DocumentEvent {
    DidOpen {
        uri: String,
        language_id: String,
        version: i32,
        text: Vec<u16>,
    },
    DidChange {
        uri: String,
        version: i32,
        content_changes: Vec<Utf16ContentChange>,
    },
    DidClose {
        uri: String,
    },
}

impl Utf16DocumentEvent {
    /// Encode one JSON-RPC notification as UTF-8 JSON without framing headers.
    /// Keep isolated surrogates as `\uXXXX` escapes. A scalar-only decoder
    /// such as [`super::rpc::RpcMessage::from_json`] rejects those escapes.
    pub fn to_json(&self) -> String {
        let mut json = String::new();
        self.write_json(&mut json).unwrap();
        json
    }

    pub(super) fn write_json(&self, out: &mut impl fmt::Write) -> fmt::Result {
        let (suffix, uri) = match self {
            Self::DidOpen { uri, .. } => ("didOpen", uri),
            Self::DidChange { uri, .. } => ("didChange", uri),
            Self::DidClose { uri } => ("didClose", uri),
        };
        write!(
            out,
            "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/{suffix}\",\"params\":{{\"textDocument\":{{\"uri\":"
        )?;
        write_json_string(out, uri.encode_utf16())?;
        match self {
            Self::DidOpen {
                language_id,
                version,
                text,
                ..
            } => {
                out.write_str(",\"languageId\":")?;
                write_json_string(out, language_id.encode_utf16())?;
                out.write_str(",\"text\":")?;
                write_json_string(out, text.iter().copied())?;
                write!(out, ",\"version\":{version}}}")?;
            }
            Self::DidChange {
                version,
                content_changes,
                ..
            } => {
                write!(out, ",\"version\":{version}}},\"contentChanges\":[")?;
                for (index, change) in content_changes.iter().enumerate() {
                    if index != 0 {
                        out.write_char(',')?;
                    }
                    out.write_char('{')?;
                    if let Some(range) = change.range {
                        write!(
                            out,
                            "\"range\":{{\"start\":{{\"line\":{},\"character\":{}}},\"end\":{{\"line\":{},\"character\":{}}}}},",
                            range.start.line,
                            range.start.character,
                            range.end.line,
                            range.end.character
                        )?;
                    }
                    out.write_str("\"text\":")?;
                    write_json_string(out, change.text.iter().copied())?;
                    out.write_char('}')?;
                }
                out.write_char(']')?;
            }
            Self::DidClose { .. } => out.write_char('}')?,
        }
        out.write_str("}}")
    }
}

/// One file's contribution to an in-flight workspace mapping. The workspace
/// holds weak links so that dropping a request also drops its mappings.
#[derive(Debug)]
pub(super) struct Utf16RequestSnapshot {
    id: Utf16DocumentId,
    pub(super) version: i32,
    pub(super) synced: Text,
    changes: Arc<Mutex<ChangeDesc>>,
}

impl Utf16RequestSnapshot {
    pub(super) fn id(&self) -> &Utf16DocumentId {
        &self.id
    }

    /// Compose the synchronized transitions with the latest pending changes.
    /// A reopened URI cannot be mapped from this snapshot.
    pub(super) fn draft_changes(&self, file: &Utf16WorkspaceFile) -> Option<ChangeDesc> {
        (self.id.same_lifetime(file.id()) || self.id.same_lifetime(file.active_id())).then(|| {
            self.changes
                .lock()
                .expect("UTF-16 request mapping lock is valid")
                .compose(file.pending_desc())
                .expect("request mapping ends at the synchronized document")
        })
    }
}

/// The synchronized text and the latest accepted draft for one open document.
#[derive(Debug)]
pub struct Utf16WorkspaceFile {
    id: Utf16DocumentId,
    attachment: Option<Utf16DocumentId>,
    language_id: String,
    version: i32,
    synced: Text,
    draft: Text,
    pending: ChangeSet,
    request_mappings: Mutex<Vec<Weak<Mutex<ChangeDesc>>>>,
    // Composed pending changes can become empty again after accepted edits.
    edit_guard: Arc<()>,
    pending_diagnostics_sync: Option<Arc<()>>,
    pub(super) signature_anchors: DraftAnchors,
}

impl Utf16WorkspaceFile {
    pub fn id(&self) -> &Utf16DocumentId {
        &self.id
    }

    pub(super) fn active_id(&self) -> &Utf16DocumentId {
        self.attachment.as_ref().unwrap_or(&self.id)
    }

    pub fn language_id(&self) -> &str {
        &self.language_id
    }

    fn open_event(&self) -> Utf16DocumentEvent {
        Utf16DocumentEvent::DidOpen {
            uri: self.id.uri().into(),
            language_id: self.language_id.clone(),
            version: self.version,
            text: self.synced.to_units(),
        }
    }

    pub fn version(&self) -> i32 {
        self.version
    }

    pub fn synced(&self) -> &Text {
        &self.synced
    }

    pub fn draft(&self) -> &Text {
        &self.draft
    }

    pub fn has_pending_changes(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(super) fn pending_desc(&self) -> &ChangeDesc {
        self.pending.desc()
    }

    pub(super) fn request_snapshot(&self, id: &Utf16DocumentId) -> Utf16RequestSnapshot {
        let changes = Arc::new(Mutex::new(empty_changes(&self.synced).desc().clone()));
        let mut mappings = self
            .request_mappings
            .lock()
            .expect("UTF-16 request mapping list lock is valid");
        mappings.retain(|link| link.strong_count() != 0);
        mappings.push(Arc::downgrade(&changes));
        Utf16RequestSnapshot {
            id: id.clone(),
            version: self.version,
            synced: self.synced.clone(),
            changes,
        }
    }

    fn advance_request_mappings(&mut self) {
        let pending = self.pending.desc();
        self.request_mappings
            .get_mut()
            .expect("UTF-16 request mapping list lock is valid")
            .retain(|link| {
                let Some(mapping) = link.upgrade() else {
                    return false;
                };
                let mut changes = mapping
                    .lock()
                    .expect("UTF-16 request mapping lock is valid");
                *changes = changes
                    .compose(pending)
                    .expect("request mapping ends at the previous synchronized document");
                true
            });
    }

    pub(super) fn edit_guard(&self) -> &Arc<()> {
        &self.edit_guard
    }

    /// Plan a formatting reply for this file's current synchronized version,
    /// through its pending changes. `current` supplies the draft's editor
    /// configuration and must contain the exact draft text. An intervening
    /// sync that advanced the version invalidates this use of the reply.
    ///
    /// The caller keeps the original document ID and version, runs the
    /// transaction hooks, and records only the accepted changes.
    pub fn formatting_edits(
        &self,
        version: i32,
        current: &EditorState,
        edits: &[Utf16TextEdit],
    ) -> Result<Option<TransactionPlan>, LspError> {
        if version != self.version {
            return Err(LspError::VersionMismatch {
                uri: self.id.uri().into(),
                requested: version,
                snapshot: Some(self.version),
            });
        }
        formatting_edits_utf16(&self.synced, current, &self.pending, edits)
    }
}

/// Lossless document state for one initialized server session. The caller
/// supplies accepted edits and sends the returned events in order. The
/// workspace does not send notifications or manage retries.
#[derive(Debug, Default)]
pub struct Utf16DocumentWorkspace {
    files: Vec<Utf16WorkspaceFile>,
    closed_versions: HashMap<String, i32>,
}

impl Utf16DocumentWorkspace {
    /// Look up a document by open lifetime. IDs from other workspaces and
    /// IDs from before a close do not name open documents here.
    pub fn file(&self, id: &Utf16DocumentId) -> Option<&Utf16WorkspaceFile> {
        self.index(id).map(|index| &self.files[index])
    }

    pub(super) fn invalidate_signature_requests(&mut self, id: &Utf16DocumentId) {
        if let Some(index) = self.index(id) {
            self.files[index].signature_anchors.invalidate_requests();
        }
    }

    pub(super) fn document_ids(&self) -> Vec<Utf16DocumentId> {
        self.files
            .iter()
            .map(|file| file.active_id().clone())
            .collect()
    }

    pub fn files(&self) -> &[Utf16WorkspaceFile] {
        &self.files
    }

    pub fn file_by_uri(&self, uri: &str) -> Option<&Utf16WorkspaceFile> {
        self.files.iter().find(|file| file.id.uri() == uri)
    }

    pub(super) fn last_closed_version(&self, uri: &str) -> Option<i32> {
        self.closed_versions.get(uri).copied()
    }

    pub(super) fn capture_request_targets(&self) -> HashMap<String, Utf16RequestSnapshot> {
        self.files
            .iter()
            .map(|file| (file.id.uri().into(), file.request_snapshot(file.id())))
            .collect()
    }

    pub(super) fn open_events(&self) -> Vec<Utf16DocumentEvent> {
        self.files
            .iter()
            .map(Utf16WorkspaceFile::open_event)
            .collect()
    }

    /// Open a URI at version zero, or one more than its last closed version.
    /// A URI can be open only once at a time.
    pub fn open_file(
        &mut self,
        uri: impl Into<String>,
        language_id: impl Into<String>,
        doc: Text,
    ) -> Result<(Utf16DocumentId, Utf16DocumentEvent), LspError> {
        let uri = uri.into();
        if self.file_by_uri(&uri).is_some() {
            return Err(LspError::DocumentAlreadyOpen(uri));
        }
        let version = next_version(&uri, self.closed_versions.get(&uri).copied().unwrap_or(-1))?;
        let id = Utf16DocumentId(Arc::from(uri.as_str()));
        let file = Utf16WorkspaceFile {
            id: id.clone(),
            attachment: None,
            language_id: language_id.into(),
            version,
            synced: doc.clone(),
            pending: empty_changes(&doc),
            request_mappings: Mutex::default(),
            draft: doc,
            edit_guard: Arc::new(()),
            pending_diagnostics_sync: None,
            signature_anchors: DraftAnchors::default(),
        };
        let event = file.open_event();
        self.files.push(file);
        Ok((id, event))
    }

    /// Compose accepted changes against the current draft. Compare the start
    /// document including stored line breaks, not only its length or flattened
    /// units. A mismatched start or change set leaves the workspace unchanged.
    /// Map signature anchors through this edit as one transaction. Use
    /// [`Self::record_view_update`] instead for a batch or explicit selection.
    /// This does not run editor hooks or check selection/configuration identity.
    pub fn record_change(
        &mut self,
        id: &Utf16DocumentId,
        start: &Text,
        accepted: &ChangeSet,
    ) -> Result<(), LspError> {
        self.record_update(id, start, accepted, [accepted], false)
    }

    /// Record an accepted lossless view update once. Map a displayed signature
    /// anchor through each transaction, and the pending request through the
    /// composed edit. An explicit selection (even the same caret) invalidates
    /// the pending request without closing the tooltip.
    pub fn record_view_update(
        &mut self,
        id: &Utf16DocumentId,
        update: &ViewUpdate,
    ) -> Result<(), LspError> {
        self.record_update(
            id,
            update.start_state().text(),
            update.changes(),
            update.transactions().iter().map(|step| step.changes()),
            update.selection_set(),
        )
    }

    /// Record an accepted view update and plan a diagnostics sync after a
    /// document change. A selection-only update does not request a timer.
    /// When a timer fires, call [`Self::sync`] with the current sync kind and
    /// send the resulting events in order.
    pub fn record_view_update_with_diagnostics_sync(
        &mut self,
        id: &Utf16DocumentId,
        update: &ViewUpdate,
    ) -> Result<Option<Utf16DiagnosticsSyncTimer>, LspError> {
        self.record_view_update(id, update)?;
        Ok(update.doc_changed().then(|| {
            let index = self.index(id).expect("recorded open document");
            let pending = Arc::new(());
            let edit = Arc::downgrade(&pending);
            self.files[index].pending_diagnostics_sync = Some(pending);
            Utf16DiagnosticsSyncTimer {
                document: id.clone(),
                edit,
            }
        }))
    }

    fn record_update<'a>(
        &mut self,
        id: &Utf16DocumentId,
        start: &Text,
        composed: &ChangeSet,
        steps: impl IntoIterator<Item = &'a ChangeSet>,
        selection_set: bool,
    ) -> Result<(), LspError> {
        let index = self.index(id).ok_or_else(|| missing(id))?;
        let file = &mut self.files[index];
        if &file.draft != start {
            return Err(LspError::InvalidChangeSet);
        }
        let draft = composed
            .apply(start)
            .map_err(|_| LspError::InvalidChangeSet)?;
        let pending = file
            .pending
            .compose(composed)
            .map_err(|_| LspError::InvalidChangeSet)?;
        file.draft = draft;
        file.pending = pending;
        if !composed.is_empty() {
            file.pending_diagnostics_sync = None;
        }
        let map = |anchors: &mut DraftAnchors, kind, changes: &ChangeSet| {
            anchors.map(Some(kind), |offset| {
                changes
                    .map_pos(offset, Assoc::Before, MapMode::Simple)
                    .expect("signature anchor is within the document")
            });
        };
        let mut edited = false;
        for step in steps.into_iter().filter(|step| !step.is_empty()) {
            edited = true;
            map(&mut file.signature_anchors, AnchorKind::Tooltip, step);
        }
        if edited {
            file.edit_guard = Arc::new(());
        }
        if selection_set {
            file.signature_anchors.invalidate_requests();
        } else if !composed.is_empty() {
            map(&mut file.signature_anchors, AnchorKind::Request, composed);
        }
        Ok(())
    }

    /// Advance each file with nonempty composed changes once, in open order.
    /// An equal-text replacement still counts. Positions refer to the previous
    /// synchronized text. Disabled sync still advances local snapshots and
    /// versions, without returning change events. An error leaves all files unchanged.
    pub fn sync(&mut self, kind: SyncKind) -> Result<Vec<Utf16DocumentEvent>, LspError> {
        let updates = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| file.has_pending_changes())
            .map(|(index, file)| {
                let uri = file.id.uri();
                let version = next_version(uri, file.version)?;
                let content_changes = content_changes_utf16(&file.synced, &file.pending, kind)?;
                let event = (!content_changes.is_empty()).then(|| Utf16DocumentEvent::DidChange {
                    uri: uri.into(),
                    version,
                    content_changes,
                });
                Ok((index, version, event))
            })
            .collect::<Result<Vec<_>, LspError>>()?;
        let mut events = Vec::new();
        for (index, version, event) in updates {
            let file = &mut self.files[index];
            file.advance_request_mappings();
            file.version = version;
            file.synced = file.draft.clone();
            file.pending = empty_changes(&file.draft);
            events.extend(event);
        }
        Ok(events)
    }

    /// Close just this open lifetime. Discard unsynchronized changes and
    /// remember the last synchronized version for a later open of the URI.
    pub fn close_file(&mut self, id: &Utf16DocumentId) -> Result<Utf16DocumentEvent, LspError> {
        let index = self.index(id).ok_or_else(|| missing(id))?;
        let file = self.files.remove(index);
        let uri = id.uri().to_owned();
        self.closed_versions.insert(uri.clone(), file.version);
        Ok(Utf16DocumentEvent::DidClose { uri })
    }

    pub(super) fn attach(
        &mut self,
        file: &Utf16DocumentId,
        doc: &Text,
    ) -> Result<Utf16DocumentId, LspError> {
        let index = self.index(file).ok_or_else(|| missing(file))?;
        let file = &mut self.files[index];
        if file.attachment.is_some() {
            return Err(LspError::DocumentAlreadyOpen(file.id.uri().into()));
        }
        if file.draft() != doc {
            return Err(LspError::InvalidChangeSet);
        }
        let attachment = Utf16DocumentId(Arc::from(file.id.uri()));
        file.attachment = Some(attachment.clone());
        Ok(attachment)
    }

    pub(super) fn detach(&mut self, id: &Utf16DocumentId) {
        if let Some(index) = self.index(id) {
            self.files[index].attachment = None;
        }
    }

    fn index(&self, id: &Utf16DocumentId) -> Option<usize> {
        self.files.iter().position(|file| {
            file.id.same_lifetime(id)
                || file
                    .attachment
                    .as_ref()
                    .is_some_and(|a| a.same_lifetime(id))
        })
    }
}

fn empty_changes(doc: &Text) -> ChangeSet {
    ChangeSet::of(doc.len(), []).expect("text has a valid length")
}

fn next_version(uri: &str, previous: i32) -> Result<i32, LspError> {
    previous
        .checked_add(1)
        .ok_or_else(|| LspError::DocumentVersionExhausted(uri.into()))
}

fn missing(id: &Utf16DocumentId) -> LspError {
    LspError::MissingDocument(id.uri().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utf16::Change;

    #[test]
    fn version_exhaustion_leaves_every_file_unchanged() {
        let mut workspace = Utf16DocumentWorkspace::default();
        let doc = Text::default();
        let (a, _) = workspace.open_file("a", "", doc.clone()).unwrap();
        let (b, _) = workspace.open_file("b", "", doc.clone()).unwrap();
        let change = ChangeSet::of(
            0,
            [Change::new(0..0, Text::from_lines(&[&[0xd800]]).unwrap())],
        )
        .unwrap();
        for id in [&a, &b] {
            workspace.record_change(id, &doc, &change).unwrap();
        }
        workspace.files[1].version = i32::MAX;
        let exhausted = LspError::DocumentVersionExhausted("b".into());
        assert_eq!(
            workspace.sync(SyncKind::Incremental),
            Err(exhausted.clone())
        );
        for (id, version) in [(&a, 0), (&b, i32::MAX)] {
            let file = workspace.file(id).unwrap();
            assert_eq!(file.version(), version);
            assert_eq!(file.synced(), &doc);
            assert_eq!(file.draft().to_units(), [0xd800]);
            assert_eq!(file.pending, change);
        }
        workspace.close_file(&b).unwrap();
        assert!(matches!(workspace.open_file("b", "", doc), Err(error) if error == exhausted));
        assert!(workspace.file(&b).is_none());
        assert_eq!(workspace.sync(SyncKind::Incremental).unwrap().len(), 1);
    }
}
