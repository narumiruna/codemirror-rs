use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, LazyLock, RwLock, Weak},
    time::Instant,
};

use serde_json::Value;

mod signatures;
use signatures::SignatureInput;

use crate::{
    utf16::{ChangeSet, Extension, Text},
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
    clock: Option<Arc<dyn Fn() -> Instant + Send + Sync>>,
    auto_sync: bool,
    sync_deadlines: HashMap<String, Instant>,
    signatures: Option<SignatureInput>,
}

impl Utf16LspClient {
    pub(super) fn timed(clock: Arc<dyn Fn() -> Instant + Send + Sync>, auto_sync: bool) -> Self {
        Self {
            state: Arc::new(RwLock::new(ClientState {
                clock: Some(clock),
                auto_sync,
                ..Default::default()
            })),
        }
    }

    pub(super) fn sync_deadline(&self) -> Option<Instant> {
        self.state
            .read()
            .unwrap()
            .sync_deadlines
            .values()
            .copied()
            .min()
    }

    pub(super) fn take_due(&mut self, now: Instant) -> Result<Vec<Utf16DocumentEvent>, LspError> {
        let mut state = self.state.write().unwrap();
        let before = state.sync_deadlines.len();
        state.sync_deadlines.retain(|_, deadline| *deadline > now);
        if state.sync_deadlines.len() == before {
            Ok(state.connection.take_ready())
        } else {
            drop(state);
            self.flush()
        }
    }

    /// Bind a URI and a host-supplied language ID to a lossless editor view.
    /// Installing the binding opens the document. Removing the binding or
    /// dropping or resetting the view closes that lifetime. A URI already
    /// open in this client fails plugin construction. Only one LSP binding
    /// can be active in a view.
    pub fn plugin(&self, uri: impl Into<String>, language_id: impl Into<String>) -> Extension {
        PLUGIN.of(Binding {
            client: Arc::downgrade(&self.state),
            file: FileBinding::New(uri.into(), language_id.into()),
        })
    }

    /// Open a host-owned document without displaying a view. The URI is an opaque key.
    /// Only the host supplies text. Reconnect sends the synchronized snapshot of this file.
    pub fn open_document(
        &self,
        uri: &str,
        language: &str,
        text: Text,
    ) -> Result<WorkspaceDocument, LspError> {
        let mut state = self.state.write().unwrap();
        let (id, event) = state.workspace.open_file(uri, language, text)?;
        state.connection.queue(event);
        Ok(WorkspaceDocument(id))
    }

    /// Bind a single editor to the current draft. Dropping it does not close the document.
    /// A replacement must start with the same draft and gets a fresh attachment identity.
    pub fn document_plugin(&self, file: &WorkspaceDocument) -> Extension {
        PLUGIN.of(Binding {
            client: Arc::downgrade(&self.state),
            file: FileBinding::Retained(file.0.clone()),
        })
    }

    /// Record accepted changes to a hidden document. For a displayed document dispatch in its view instead.
    pub fn update_document(
        &self,
        file: &WorkspaceDocument,
        start: &Text,
        changes: &ChangeSet,
    ) -> Result<(), LspError> {
        let mut state = self.state.write().unwrap();
        file.check_hidden(&state)?;
        state.workspace.record_change(&file.0, start, changes)?;
        if !changes.is_empty()
            && state.auto_sync
            && let Some(clock) = &state.clock
        {
            let due = clock() + super::diagnostics::SYNC_DELAY;
            state.sync_deadlines.insert(file.0.uri().into(), due);
        }
        Ok(())
    }

    /// Close the host-owned file. First detach its view. Old handles cannot close a reopened URI.
    pub fn close_document(&self, file: &WorkspaceDocument) -> Result<(), LspError> {
        let mut state = self.state.write().unwrap();
        file.check_hidden(&state)?;
        let event = state.workspace.close_file(&file.0)?;
        state.sync_deadlines.remove(file.0.uri());
        state.connection.queue(event);
        Ok(())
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
            ..
        } = &mut *self.state.write().unwrap();
        connection.connecting(|| workspace.open_events())
    }

    /// Mark the session ready after the host queues `initialized`. Keep any
    /// captured events. If the host did not call [`Self::connecting`], start
    /// with the synchronized snapshots of all attached views.
    pub fn connected(&mut self, capabilities: &Value) -> Result<(), LspError> {
        let mut state = self.state.write().unwrap();
        let ClientState {
            workspace,
            connection,
            ..
        } = &mut *state;
        connection.connected(capabilities, || workspace.open_events())?;
        if let Some(clock) = &state.clock
            && let Some(provider) = capabilities
                .get("signatureHelpProvider")
                .filter(|v| v.is_object() || **v == true)
        {
            state.signatures = Some(SignatureInput::new(clock(), provider));
        }
        Ok(())
    }

    /// On connection loss or initialization failure, discard queued events.
    /// Keep the attached views, versions, pending edits, and last sync mode.
    /// The host must discard its unsent events and ignore replies to its old
    /// requests. Disconnect does not end a document's open lifetime.
    pub fn disconnected(&mut self) {
        let mut state = self.state.write().unwrap();
        state.signatures = None;
        state.connection.disconnected();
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
            ..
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

/// A file whose open lifetime is controlled by the host rather than an editor.
#[derive(Debug, Clone)]
pub struct WorkspaceDocument(Utf16DocumentId);

impl WorkspaceDocument {
    pub fn id(&self) -> &Utf16DocumentId {
        &self.0
    }
    fn check_hidden(&self, state: &ClientState) -> Result<(), LspError> {
        let file = state
            .workspace
            .file(&self.0)
            .ok_or_else(|| LspError::MissingDocument(self.0.uri().into()))?;
        if !file.active_id().same_lifetime(&self.0) {
            return Err(LspError::DocumentAlreadyOpen(self.0.uri().into()));
        }
        Ok(())
    }
}

enum FileBinding {
    New(String, String),
    Retained(Utf16DocumentId),
}
struct Binding {
    client: Weak<RwLock<ClientState>>,
    file: FileBinding,
}

static PLUGIN: LazyLock<ViewPluginType<Binding, Attachment>> = LazyLock::new(|| {
    ViewPluginType::define(|context, binding: &Binding| {
        let client = binding
            .client
            .upgrade()
            .ok_or_else(|| ViewException::new("LSP client was dropped"))?;
        let mut state = client.write().map_err(view_error)?;
        let id = match &binding.file {
            FileBinding::New(uri, language) => {
                let (id, open) = state
                    .workspace
                    .open_file(uri, language, context.state.text().clone())
                    .map_err(view_error)?;
                state.connection.queue(open);
                id
            }
            FileBinding::Retained(file) => state
                .workspace
                .attach(file, context.state.text())
                .map_err(view_error)?,
        };
        Ok(Attachment {
            client: binding.client.clone(),
            retained: matches!(binding.file, FileBinding::Retained(_)),
            id,
        })
    })
});

struct Attachment {
    retained: bool,
    client: Weak<RwLock<ClientState>>,
    id: Utf16DocumentId,
}

impl ViewPlugin for Attachment {
    fn update(&mut self, update: &ViewUpdate) -> Result<(), ViewException> {
        if let Some(client) = self.client.upgrade() {
            let mut state = client.write().map_err(view_error)?;
            state
                .workspace
                .record_view_update(&self.id, update)
                .map_err(view_error)?;
            if let Some(clock) = &state.clock {
                let now = clock();
                if state.auto_sync && update.doc_changed() {
                    state
                        .sync_deadlines
                        .insert(self.id.uri().into(), now + super::diagnostics::SYNC_DELAY);
                }
                if let Some(input) = &mut state.signatures
                    && input.update(&self.id, update, now)
                {
                    // A newer trigger supersedes an admitted signature even when the
                    // writer cannot yet send didChange or the replacement request.
                    state.workspace.invalidate_signature_requests(&self.id);
                }
            }
        }
        Ok(())
    }

    fn destroy(&mut self) -> Result<(), ViewException> {
        if let Some(client) = self.client.upgrade() {
            let mut state = client.write().map_err(view_error)?;
            if self.retained {
                state.workspace.detach(&self.id);
            } else {
                let close = state.workspace.close_file(&self.id).map_err(view_error)?;
                state.sync_deadlines.remove(self.id.uri());
                state.connection.queue(close);
            }
            if let Some(input) = &mut state.signatures {
                input.remove(self.id.uri());
            }
        }
        Ok(())
    }
}

fn view_error(error: impl fmt::Display) -> ViewException {
    ViewException::new(error.to_string())
}
