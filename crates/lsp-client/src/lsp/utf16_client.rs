use std::{
    fmt,
    sync::{Arc, LazyLock, RwLock, Weak},
};

use serde_json::Value;

use crate::{
    utf16::Extension,
    view::utf16::{EditorView, ViewException, ViewPlugin, ViewPluginType, ViewUpdate},
};

use super::{
    LspError, Utf16DocumentEvent, Utf16DocumentId, Utf16DocumentWorkspace,
    connection::DocumentConnection,
};

/// Lossless editor attachments and document synchronization for one language server.
/// The host owns the RPC session, transport, timers, and feature requests.
#[derive(Default)]
pub struct Utf16LspClient {
    state: Arc<RwLock<ClientState>>,
}

#[derive(Default)]
struct ClientState {
    workspace: Utf16DocumentWorkspace,
    connection: DocumentConnection<Utf16DocumentEvent>,
}

impl Utf16LspClient {
    /// Bind a URI and a host-supplied language ID to a lossless editor view.
    /// Installing the binding opens the document. Removing the binding or
    /// dropping or resetting the view closes that lifetime. A URI already
    /// open in this client fails plugin construction. Only one LSP binding
    /// can be active in a view.
    pub fn plugin(&self, uri: impl Into<String>, language_id: impl Into<String>) -> Extension {
        PLUGIN.of(Binding {
            client: Arc::downgrade(&self.state),
            uri: uri.into(),
            language_id: language_id.into(),
        })
    }

    /// Return the current document ID if the view is attached to this client.
    pub fn document_id(&self, view: &EditorView) -> Option<Utf16DocumentId> {
        let plugin = view.plugin(&PLUGIN)?;
        Weak::ptr_eq(&plugin.client, &Arc::downgrade(&self.state)).then(|| plugin.id.clone())
    }

    /// Start queueing document events when the host queues `initialize`.
    /// The queue starts with the synchronized snapshots of all attached views.
    pub fn connecting(&mut self) -> Result<(), LspError> {
        let ClientState {
            workspace,
            connection,
        } = &mut *self.state.write().unwrap();
        connection.connecting(|| workspace.open_events())
    }

    /// Mark the session ready after the host queues `initialized`. Keep any
    /// captured events. If the host did not call [`Self::connecting`], start
    /// with the synchronized snapshots of all attached views.
    pub fn connected(&mut self, capabilities: &Value) -> Result<(), LspError> {
        let ClientState {
            workspace,
            connection,
        } = &mut *self.state.write().unwrap();
        connection.connected(capabilities, || workspace.open_events())
    }

    /// On connection loss or initialization failure, discard queued events.
    /// Keep the attached views, versions, pending edits, and last sync mode.
    /// The host must discard its unsent events and ignore replies to its old
    /// requests. Disconnect does not end a document's open lifetime.
    pub fn disconnected(&mut self) {
        self.state.write().unwrap().connection.disconnected();
    }

    /// Advance synchronized snapshots and take the ordered document events.
    /// While disconnected, leave pending edits alone. During initialization,
    /// queue changes using the last negotiated mode (full text on first
    /// connect) and return no events. The first ready flush returns those
    /// events before changes prepared in the new mode.
    ///
    /// Send the batch in order before subsequent feature requests. If the
    /// transport cannot accept it all, retain and retry the unsent suffix.
    pub fn flush(&mut self) -> Result<Vec<Utf16DocumentEvent>, LspError> {
        let ClientState {
            workspace,
            connection,
        } = &mut *self.state.write().unwrap();
        connection.flush(|kind| workspace.sync(kind))
    }

    /// Inspect drafts or prepare and resolve feature requests. Apply any
    /// returned edits after the callback. The callback runs with the client
    /// locked. It must not call back into this client or update, create, or
    /// destroy an attached view.
    pub fn with_workspace<T>(&self, inspect: impl FnOnce(&Utf16DocumentWorkspace) -> T) -> T {
        inspect(&self.state.read().unwrap().workspace)
    }
}

struct Binding {
    client: Weak<RwLock<ClientState>>,
    uri: String,
    language_id: String,
}

static PLUGIN: LazyLock<ViewPluginType<Binding, Attachment>> = LazyLock::new(|| {
    ViewPluginType::define(|context, binding: &Binding| {
        let client = binding
            .client
            .upgrade()
            .ok_or_else(|| ViewException::new("LSP client was dropped"))?;
        let mut state = client.write().map_err(view_error)?;
        let (id, open) = state
            .workspace
            .open_file(
                binding.uri.clone(),
                binding.language_id.clone(),
                context.state.text().clone(),
            )
            .map_err(view_error)?;
        state.connection.queue(open);
        Ok(Attachment {
            client: binding.client.clone(),
            id,
        })
    })
});

struct Attachment {
    client: Weak<RwLock<ClientState>>,
    id: Utf16DocumentId,
}

impl ViewPlugin for Attachment {
    fn update(&mut self, update: &ViewUpdate) -> Result<(), ViewException> {
        if let Some(client) = self.client.upgrade() {
            client
                .write()
                .map_err(view_error)?
                .workspace
                .record_view_update(&self.id, update)
                .map_err(view_error)?;
        }
        Ok(())
    }

    fn destroy(&mut self) -> Result<(), ViewException> {
        if let Some(client) = self.client.upgrade() {
            let mut state = client.write().map_err(view_error)?;
            let close = state.workspace.close_file(&self.id).map_err(view_error)?;
            state.connection.queue(close);
        }
        Ok(())
    }
}

fn view_error(error: impl fmt::Display) -> ViewException {
    ViewException::new(error.to_string())
}
