//! Headless editor attachment based on `@codemirror/lsp-client` 6.3.1.
//! See `docs/licenses/codemirror-lsp-client.txt`.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use serde_json::Value;

use crate::view::{EditorView, PluginId, ViewException, ViewPlugin, ViewUpdate};

use super::{
    DiagnosticsSyncTimer, DocumentWorkspace, LspError, SyncKind, diagnostics::DiagnosticsSync,
};

/// The documents and editor attachments for one language server.
///
/// The host owns the RPC session and transport. Call [`Self::connecting`] when
/// the session queues `initialize`, and [`Self::connected`] after it queues
/// `initialized`. Flush before preparing or sending feature requests. No
/// editor callback performs I/O or starts a timer.
#[derive(Default)]
pub struct LspClient {
    state: Rc<RefCell<ClientState>>,
}

#[derive(Default)]
struct ClientState {
    workspace: DocumentWorkspace,
    connection: Connection,
    notifications: Vec<Value>,
}

enum Connection {
    Disconnected(SyncKind),
    Initializing(SyncKind),
    Ready(SyncKind),
}

impl Default for Connection {
    fn default() -> Self {
        Self::Disconnected(SyncKind::Full)
    }
}

impl LspClient {
    /// Attach an editor and take its current document as the opening snapshot.
    /// The host supplies the language ID, or an empty string if unknown. Each
    /// URI can have only one attached editor. An explicit selection update
    /// invalidates pending signature replies without closing visible tooltips.
    /// Map pending request anchors through document edits that do not set a
    /// selection. Map visible tooltip anchors through each edit transaction.
    /// A flush combines pending edits into one notification per changed file
    /// when sync is enabled. Remove the plugin or drop the view to close the
    /// file and discard its pending edits.
    pub fn attach<M: Clone>(
        &mut self,
        view: &mut EditorView<M>,
        uri: impl Into<String>,
        language_id: impl Into<String>,
    ) -> Result<PluginId, LspError> {
        self.attach_inner(view, uri.into(), language_id.into(), None)
    }

    /// Attach an editor and request a diagnostics sync timer after each
    /// accepted view update that changes the document. Use this with push
    /// diagnostics. `on_schedule` should queue the timer for the host, not
    /// dispatch an editor update. At its deadline, call
    /// [`DiagnosticsSyncTimer::fire`] and flush the client if it returns true.
    /// Removing the attachment cancels its timer. No clock or I/O runs here.
    pub fn attach_with_diagnostics_sync<M: Clone>(
        &mut self,
        view: &mut EditorView<M>,
        uri: impl Into<String>,
        language_id: impl Into<String>,
        on_schedule: impl FnMut(DiagnosticsSyncTimer) + 'static,
    ) -> Result<PluginId, LspError> {
        self.attach_inner(
            view,
            uri.into(),
            language_id.into(),
            Some(DiagnosticsSync::new(on_schedule)),
        )
    }

    fn attach_inner<M: Clone>(
        &mut self,
        view: &mut EditorView<M>,
        uri: String,
        language_id: String,
        diagnostics_sync: Option<DiagnosticsSync>,
    ) -> Result<PluginId, LspError> {
        let mut state = self.state.borrow_mut();
        let open =
            state
                .workspace
                .open_file(uri.clone(), language_id, view.state().text().clone())?;
        state.workspace.record_editor_state(&uri, view.state());
        state.queue_lifecycle(open);
        Ok(view.add_plugin(LspPlugin {
            state: Rc::downgrade(&self.state),
            uri,
            diagnostics_sync,
        }))
    }

    /// Begin capturing document notifications for a new session. Call this
    /// when `initialize` is queued. Capture open snapshots first, then queue
    /// opens, closes, and explicit flushes in order until [`Self::connected`].
    /// If initialization fails, call [`Self::disconnected`] to discard the queue.
    pub fn connecting(&mut self) -> Result<(), LspError> {
        let mut state = self.state.borrow_mut();
        let Connection::Disconnected(sync) = state.connection else {
            return Err(LspError::AlreadyConnected);
        };
        state.notifications = state.workspace.connected().collect();
        state.connection = Connection::Initializing(sync);
        Ok(())
    }

    /// Mark an initialized session ready, keeping the notifications captured
    /// since [`Self::connecting`]. If the host did not call `connecting`, queue
    /// opens for the currently attached snapshots. Edits not captured yet use
    /// the negotiated sync mode on the next flush. Queue `initialized` before
    /// sending any document notifications.
    pub fn connected(&mut self, capabilities: &Value) -> Result<(), LspError> {
        let mut state = self.state.borrow_mut();
        if matches!(state.connection, Connection::Ready(_)) {
            return Err(LspError::AlreadyConnected);
        }
        let sync = SyncKind::from_server_capabilities(capabilities)?;
        if matches!(state.connection, Connection::Disconnected(_)) {
            state.notifications = state.workspace.connected().collect();
        }
        state.connection = Connection::Ready(sync);
        Ok(())
    }

    /// Discard the connection's queued notifications and invalidate its request
    /// mappings. Keep attached editors, synchronized snapshots, pending edits,
    /// and the last negotiated sync mode for a new session.
    pub fn disconnected(&mut self) {
        let mut state = self.state.borrow_mut();
        let sync = match state.connection {
            Connection::Disconnected(sync)
            | Connection::Initializing(sync)
            | Connection::Ready(sync) => sync,
        };
        state.connection = Connection::Disconnected(sync);
        state.notifications.clear();
        state.workspace.invalidate_mappings();
    }

    /// Advance synchronized snapshots and take the ordered notifications.
    /// While disconnected, leave pending edits alone. During initialization,
    /// prepare changes in the previous session's sync mode (full text on first
    /// connect). Keep them in order with opens and closes, but return nothing
    /// until the session is ready. The first ready flush returns queued
    /// notifications unchanged, before changes in the newly negotiated mode.
    ///
    /// Queue the entire returned batch in order before subsequent requests.
    /// On transport backpressure, retain the unsent suffix and retry it in order.
    /// On connection loss, discard the suffix and call [`Self::disconnected`].
    /// An error from this method does not advance versions or consume messages.
    pub fn flush(&mut self) -> Result<Vec<Value>, LspError> {
        let mut state = self.state.borrow_mut();
        let kind = match state.connection {
            Connection::Disconnected(_) => return Ok(Vec::new()),
            Connection::Initializing(kind) | Connection::Ready(kind) => kind,
        };
        let changes = state.workspace.sync(kind)?;
        state.notifications.extend(changes);
        if matches!(state.connection, Connection::Initializing(_)) {
            return Ok(Vec::new());
        }
        Ok(std::mem::take(&mut state.notifications))
    }

    #[cfg(unix)]
    pub(super) fn take_lifecycle(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.state.borrow_mut().notifications)
    }

    /// Inspect the current drafts or use a native request or response adapter.
    /// Apply any returned edits after this callback.
    ///
    /// # Panics
    /// Updating or destroying an attached view in the callback can cause a
    /// borrow panic.
    pub fn with_workspace<T>(&self, inspect: impl FnOnce(&DocumentWorkspace) -> T) -> T {
        inspect(&self.state.borrow().workspace)
    }
}

impl ClientState {
    fn queue_lifecycle(&mut self, notification: Value) {
        if !matches!(self.connection, Connection::Disconnected(_)) {
            self.notifications.push(notification);
        }
    }
}

struct LspPlugin {
    state: Weak<RefCell<ClientState>>,
    uri: String,
    diagnostics_sync: Option<DiagnosticsSync>,
}

impl ViewPlugin for LspPlugin {
    fn try_update(&mut self, update: &ViewUpdate<'_>) -> Result<(), ViewException> {
        let Some(state) = self.state.upgrade() else {
            return Ok(());
        };
        let mut state = state.borrow_mut();
        state
            .workspace
            .record_view_update(&self.uri, update)
            .map_err(|error| ViewException::new(error.to_string()))?;
        drop(state);
        if update.doc_changed()
            && let Some(sync) = &mut self.diagnostics_sync
        {
            sync.schedule();
        }
        Ok(())
    }

    fn destroy(&mut self) {
        self.diagnostics_sync = None;
        if let Some(state) = self.state.upgrade() {
            let mut state = state.borrow_mut();
            if let Some(close) = state.workspace.close_file(&self.uri) {
                state.queue_lifecycle(close);
            }
        }
    }
}
