//! Local continuations for Workspace.requestFile and Workspace.displayFile.
//! No receipt is serialized. The host owns it until completion or cancellation.
use super::{
    SessionDelivery, SessionError, Utf16Session, Utf16SessionHost,
    command::{authorized_view, bound, publish},
};
use crate::{
    lsp::{
        LspError, Range, Utf16DocumentId, Utf16DocumentWorkspace, Utf16LspClient,
        features::{FeatureError, Utf16NavigationLocation, Utf16NavigationRequest},
        references::{
            Utf16ReferencePanel, Utf16ReferencesRequest, Utf16ServerReference,
            get_reference_panel_utf16,
        },
        rpc::{RequestId, RpcError},
        wire,
    },
    view::utf16::EditorView,
};
use serde_json::value::RawValue;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

/// Local correlation key, independent of JSON-RPC IDs and URI spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkspaceRequestId(u64);

/// One host call, including separate requests for duplicate reference locations.
/// Keep the owned receipt with the host operation. Dropping it cancels its
/// continuation. To skip a denied preview and keep the other rows, complete it with a callback that returns None.
pub enum WorkspaceRequest {
    File(FileRequest),
    Display(DisplayRequest),
}

struct Call {
    id: WorkspaceRequestId,
    epoch: RequestId,
    source: Utf16DocumentId,
    uri: String,
    // A cold key may become resident, but must not close and reopen under a receipt.
    last_close: Option<i32>,
}
impl Call {
    fn new(
        session: &Utf16Session,
        source: &Utf16DocumentId,
        uri: &str,
    ) -> Result<Self, SessionError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| RpcError::RequestIdsExhausted)?;
        Ok(Self {
            id: WorkspaceRequestId(id),
            epoch: session.epoch.ok_or(RpcError::InvalidSessionState)?,
            source: source.clone(),
            uri: uri.into(),
            last_close: session
                .client
                .with_workspace(|ws| ws.last_closed_version(uri)),
        })
    }
    fn live(&self, ws: &Utf16DocumentWorkspace) -> bool {
        ws.file(&self.source).is_some() && ws.last_closed_version(&self.uri) == self.last_close
    }
    fn current(&self, session: &Utf16Session, host: &impl Utf16SessionHost) -> bool {
        session.epoch == Some(self.epoch)
            && host
                .view(self.source.uri())
                .is_some_and(|v| bound(session.client(), v, &self.source))
            && session.client.with_workspace(|ws| self.live(ws))
    }
}

struct Batch {
    request: Utf16ReferencesRequest,
    rows: Vec<(Utf16ServerReference, bool)>,
    remaining: usize,
}

/// A preview receipt, not permission to display or edit the returned document.
pub struct FileRequest {
    call: Call,
    rpc: RequestId,
    batch: Arc<Mutex<Option<Batch>>>,
    index: usize,
}
impl FileRequest {
    pub fn rpc_id(&self) -> RequestId {
        self.rpc
    }
    pub fn id(&self) -> WorkspaceRequestId {
        self.call.id
    }
    pub fn uri(&self) -> &str {
        &self.call.uri
    }
    /// Invoke the host only while the request is live. It can now register
    /// authorized data or return a resident file. Check the returned lifetime
    /// immediately and at the join. Only the last receipt can mount the panel.
    pub fn complete<H: Utf16SessionHost>(
        self,
        session: &Utf16Session,
        host: &mut H,
        resolve: impl FnOnce(&mut H, &str, &Utf16LspClient) -> Option<Utf16DocumentId>,
    ) -> Result<SessionDelivery, SessionError> {
        let id = self.rpc;
        let done = |applied| SessionDelivery::Command { id, applied };
        if session.epoch != Some(self.call.epoch) {
            return Ok(SessionDelivery::Ignored);
        }
        let file = if self.call.current(session, host) {
            resolve(host, self.uri(), session.client())
        } else {
            None
        };
        let batch = {
            let mut slot = self.batch.lock().unwrap();
            let batch = slot.as_mut().expect("one receipt per row");
            batch.rows[self.index].1 = file.is_some_and(|file| {
                session.client.with_workspace(|ws| {
                    self.call.live(ws) && batch.request.include_preview(ws, self.uri(), &file)
                })
            });
            batch.remaining -= 1;
            if batch.remaining != 0 {
                return Ok(SessionDelivery::WorkspacePending { id });
            }
            slot.take().unwrap()
        };
        if !host
            .view(self.call.source.uri())
            .is_some_and(|v| bound(session.client(), v, &self.call.source))
            || !batch.rows.iter().any(|(_, accepted)| *accepted)
        {
            return Ok(done(false));
        }
        let Some(view) = authorized_view(session.client(), &self.call.source, host) else {
            return Ok(done(false));
        };
        let plan = session.client.with_workspace(|ws| {
            let rows = batch
                .rows
                .into_iter()
                .filter_map(|(loc, accepted)| {
                    (accepted && batch.request.may_preview(ws, &loc.uri)).then_some(loc)
                })
                .collect::<Vec<_>>();
            batch.request.resolve_panel(view.state(), ws, Some(&rows))
        });
        match plan {
            Err(FeatureError::StaleResponse { .. }) => Ok(done(false)),
            other => Ok(done(publish(view, other?)?)),
        }
    }
}

/// One cross-file jump or reference-row activation. The host can deny by
/// dropping the receipt. Completing it never requests preview or edit access.
pub struct DisplayRequest {
    rpc: Option<RequestId>,
    call: Call,
    action: Display,
}
enum Display {
    Jump(Utf16NavigationRequest, Utf16NavigationLocation),
    Row(Utf16ReferencePanel),
}
impl DisplayRequest {
    /// The wire request for a jump. A local panel activation has none.
    pub fn rpc_id(&self) -> Option<RequestId> {
        self.rpc
    }
    pub fn id(&self) -> WorkspaceRequestId {
        self.call.id
    }
    pub fn uri(&self) -> &str {
        &self.call.uri
    }
    /// Finish on the host event loop. Invoke `display` only for a live call.
    /// Return the specific authorized editor or None, not a URI to resolve.
    pub fn complete<H: Utf16SessionHost>(
        self,
        session: &Utf16Session,
        host: &mut H,
        display: impl for<'a> FnOnce(&'a mut H, &str, &Utf16LspClient) -> Option<&'a mut EditorView>,
    ) -> Result<bool, SessionError> {
        if !self.call.current(session, host)
            || matches!(&self.action, Display::Row(p) if !p.selection_is_live())
        {
            return Ok(false);
        }
        let client = session.client();
        let Some(view) = (if self.uri() == self.call.source.uri() {
            authorized_view(client, &self.call.source, host)
        } else {
            display(host, self.uri(), client)
        }) else {
            return Ok(false);
        };
        let Some(id) = client.document_id(view).filter(|id| id.uri() == self.uri()) else {
            return Ok(false);
        };
        let plan = client.with_workspace(|ws| {
            if !self.call.live(ws) || ws.file(&id).is_none() {
                return Ok(None);
            }
            match self.action {
                Display::Jump(request, location) => {
                    let Some(jump) = request.resolve_jump_for_display(ws, &[location])? else {
                        return Ok(None);
                    };
                    jump.transaction(ws, id.uri(), Some(&id), view.state())
                }
                Display::Row(panel) => panel.activate(ws, view.state()).map(|(_, p)| Some(p)),
            }
        });
        match plan {
            Err(FeatureError::StaleResponse { .. }) => Ok(false),
            other => publish(view, other?),
        }
    }
}

impl Utf16Session {
    pub(super) fn previews(
        &self,
        rpc: RequestId,
        source: &Utf16DocumentId,
        request: Utf16ReferencesRequest,
        result: &str,
        host: &mut impl Utf16SessionHost,
    ) -> Result<SessionDelivery, SessionError> {
        let items: Vec<&RawValue> = serde_json::from_str(result).map_err(|_| invalid_location())?;
        let mut calls = Vec::new();
        let mut rows = Vec::new();
        for item in items {
            let (uri, range) = location(item)?;
            if self
                .client
                .with_workspace(|ws| request.may_preview(ws, &uri))
            {
                calls.push(Call::new(self, source, &uri)?);
                rows.push((Utf16ServerReference { uri, range }, false));
            }
        }
        if calls.is_empty() {
            return Ok(SessionDelivery::Command {
                id: rpc,
                applied: false,
            });
        }
        let batch = Arc::new(Mutex::new(Some(Batch {
            request,
            rows,
            remaining: calls.len(),
        })));
        let mut delivery = SessionDelivery::WorkspacePending { id: rpc };
        for (index, call) in calls.into_iter().enumerate() {
            let receipt = FileRequest {
                call,
                rpc,
                batch: batch.clone(),
                index,
            };
            if let Some(queue) = host.workspace_requests() {
                queue.push_back(WorkspaceRequest::File(receipt));
            } else {
                delivery = receipt.complete(self, host, Utf16SessionHost::request_file)?;
            }
        }
        Ok(delivery)
    }
    pub(super) fn navigation(
        &self,
        rpc: RequestId,
        source: &Utf16DocumentId,
        request: Utf16NavigationRequest,
        result: &str,
        host: &mut impl Utf16SessionHost,
    ) -> Result<SessionDelivery, SessionError> {
        let first = if result.starts_with('[') {
            let items: Vec<&RawValue> =
                serde_json::from_str(result).map_err(|_| invalid_location())?;
            let Some(&item) = items.first() else {
                return Ok(SessionDelivery::Command {
                    id: rpc,
                    applied: false,
                });
            };
            item
        } else {
            serde_json::from_str(result).map_err(|_| invalid_location())?
        };
        let (uri, range) = location(first)?;
        let loc = Utf16NavigationLocation { uri, range };
        self.client.with_workspace(|ws| {
            request.resolve_jump_for_display(ws, std::slice::from_ref(&loc))
        })?;
        let call = Call::new(self, source, &loc.uri)?;
        Ok(
            match self.start_display(Some(rpc), call, Display::Jump(request, loc), host)? {
                Some(applied) => SessionDelivery::Command { id: rpc, applied },
                None => SessionDelivery::WorkspacePending { id: rpc },
            },
        )
    }
    pub(super) fn display_reference(
        &self,
        source: &Utf16DocumentId,
        host: &mut impl Utf16SessionHost,
    ) -> Result<bool, SessionError> {
        let Some(panel) = host
            .view(source.uri())
            .filter(|v| bound(self.client(), v, source))
            .and_then(get_reference_panel_utf16)
            .cloned()
        else {
            return Ok(false);
        };
        if self.epoch.is_none()
            || !self
                .client
                .with_workspace(|ws| ws.file(panel.selected_document()).is_some())
        {
            return Ok(false);
        };
        let call = Call::new(self, source, panel.selected_document().uri())?;
        Ok(self
            .start_display(None, call, Display::Row(panel), host)?
            .unwrap_or(true))
    }
    fn start_display(
        &self,
        rpc: Option<RequestId>,
        call: Call,
        action: Display,
        host: &mut impl Utf16SessionHost,
    ) -> Result<Option<bool>, SessionError> {
        let cross_file = call.uri != call.source.uri();
        let request = DisplayRequest { rpc, call, action };
        if cross_file && let Some(queue) = host.workspace_requests() {
            queue.push_back(WorkspaceRequest::Display(request));
            Ok(None)
        } else {
            request
                .complete(self, host, Utf16SessionHost::display)
                .map(Some)
        }
    }
}
fn invalid_location() -> LspError {
    LspError::InvalidFormat("Location")
}
fn location(value: &RawValue) -> Result<(String, Range), LspError> {
    let fields = wire::object(value, "Location")?;
    let uri = wire::required(&fields, "uri", "Location")?;
    let range = wire::required(&fields, "range", "Location")?;
    Ok((
        serde_json::from_str(uri.get()).map_err(|_| invalid_location())?,
        wire::range(range)?,
    ))
}
