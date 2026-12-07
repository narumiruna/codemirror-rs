//! Lossless session for a host-owned message transport. Pass complete JSON bodies, not frames.
//! After an editor update or a peer message, call `poll` while the writer is writable.
//! A custom workspace can drain local preview and display receipts separately from wire traffic.
//! Wake at `next_deadline`. If the writer is blocked, `tick` runs timers without admitting traffic.
//! The session retains deferred work. It does not start processes, interpret URIs, or own a thread.

use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    num::NonZeroUsize,
    sync::Arc,
    time::{Duration, Instant},
};

use super::{
    LanguageServerExtensions, LspError, Utf16DocumentEvent, Utf16DocumentId, Utf16LspClient,
    Utf16NotificationConfig, WindowLogLevel,
    features::FeatureError,
    language_server_extensions,
    rpc::{
        LspEvent, LspSession, LspState, RawPayload, RequestId, ResponseError, RpcError, RpcMessage,
    },
};
use crate::{EditError, view::utf16::EditorView};
use serde_json::{Map, Value};

mod command;
mod completion;
mod errors;
mod notifications;
mod overlays;
pub mod stock;
mod workspace;
use command::Prepared;
pub use command::SessionCommand;
pub use completion::SessionCompletionSource;
pub use overlays::{OverlayCommand, SessionOverlay};
pub use workspace::{DisplayRequest, FileRequest, WorkspaceRequest, WorkspaceRequestId};

/// All URIs are untrusted, opaque keys. The host decides which files may be shown or changed.
pub trait Utf16SessionHost {
    /// Receive an inert log line. Escape control characters before writing to a terminal.
    fn log_message(&mut self, _level: WindowLogLevel, _message: &[u16]) {}
    /// Replace and select the input in the existing authorized rename dialog.
    fn refresh_rename(
        &mut self,
        _source: &Utf16DocumentId,
        _dialog: crate::view::utf16::panels::DialogId,
        _value: &[u16],
    ) -> bool {
        false
    }
    /// Authorize a local overlay invocation at admission and again at delivery.
    /// Revoke its host token when the pointer, active editor, or invocation changes.
    fn overlay_allowed(&self, _source: &Utf16DocumentId, _token: u64) -> bool {
        false
    }
    /// Return the currently displayed plan for a signature retrigger.
    fn signature(
        &self,
        _source: &Utf16DocumentId,
    ) -> Option<&super::signature::Utf16SignaturePlan> {
        None
    }
    /// Present inert, resolved data. None for a list or hover dismisses that overlay.
    fn present_overlay(
        &mut self,
        _source: &Utf16DocumentId,
        _token: u64,
        _overlay: SessionOverlay,
    ) -> bool {
        false
    }
    /// Opt into deferred requestFile and cross-file displayFile calls. Drain this
    /// local queue on host wakes. Resolve each receipt once, outside RPC routing.
    /// None uses the synchronous resident-file callbacks below.
    fn workspace_requests(&mut self) -> Option<&mut VecDeque<WorkspaceRequest>> {
        None
    }
    /// Look up an existing source without opening it or changing focus.
    fn view(&self, uri: &str) -> Option<&EditorView>;
    /// Authorize a preview without displaying a view. A custom workspace may supply a
    /// host-owned document here. Never interpret the supplied URI as a path or URL.
    fn request_file(&mut self, uri: &str, client: &Utf16LspClient) -> Option<Utf16DocumentId> {
        client.document_id(self.view(uri)?)
    }
    /// Authorize display of the requested destination and return its attached editor.
    fn display(&mut self, uri: &str, client: &Utf16LspClient) -> Option<&mut EditorView>;
    /// Authorize a server-initiated workspace edit without changing the displayed file.
    /// A custom host can bind a headless editor to a retained document here. The session
    /// checks all identities, drafts, read-only states and transaction filters before editing.
    fn workspace_updates(
        &mut self,
        uris: &[&str],
        _client: &Utf16LspClient,
    ) -> Option<Vec<&mut EditorView>> {
        self.authorize_updates(uris)
    }
    /// Authorize the complete set of existing targets. Return exclusive views in the given order.
    fn authorize_updates(&mut self, uris: &[&str]) -> Option<Vec<&mut EditorView>>;
}

#[derive(Debug)]
pub enum SessionError {
    Protocol(RpcError),
    Feature(FeatureError),
    Editor(EditError),
}
impl From<RpcError> for SessionError {
    fn from(e: RpcError) -> Self {
        Self::Protocol(e)
    }
}
impl From<FeatureError> for SessionError {
    fn from(e: FeatureError) -> Self {
        Self::Feature(e)
    }
}
impl From<LspError> for SessionError {
    fn from(e: LspError) -> Self {
        Self::Feature(e.into())
    }
}
impl From<EditError> for SessionError {
    fn from(e: EditError) -> Self {
        Self::Editor(e)
    }
}
impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Protocol(e) => e.fmt(f),
            Self::Feature(e) => e.fmt(f),
            Self::Editor(e) => write!(f, "editor transaction failed: {e:?}"),
        }
    }
}
impl std::error::Error for SessionError {}

/// Outcome of admitting one outgoing item. Keep polling until `Idle`.
#[derive(Debug, PartialEq)]
pub enum SessionPoll {
    Send(String),
    TimedOut(RequestId),
    Declined,
    Idle,
}

#[derive(Debug, PartialEq)]
pub enum SessionDelivery {
    Ready,
    /// The wire reply matched. Publication now waits for local workspace receipts.
    WorkspacePending {
        id: RequestId,
    },
    /// A matching reply was delivered. False indicates a null, stale, unauthorized or empty result.
    Command {
        id: RequestId,
        applied: bool,
    },
    Rejected {
        id: RequestId,
        error: ResponseError,
    },
    /// Observation after routing. Do not dispatch this notification again.
    Notification {
        method: String,
        params_json: Option<String>,
    },
    Ignored,
}

enum Deferred {
    Command(Utf16DocumentId, SessionCommand),
    Completion(
        Utf16DocumentId,
        u64,
        super::features::Utf16CompletionTrigger,
        completion::Query,
    ),
    Notification(String),
}
struct Pending {
    source: Utf16DocumentId,
    request: Prepared,
    deadline: Instant,
}

const LIMIT: usize = 128;

/// A single client across replacement transports. The initialization request ID identifies
/// the transport lifetime. Even a delayed notification must carry that lifetime to `receive`.
pub struct Utf16Session {
    bundle: LanguageServerExtensions,
    client: Utf16LspClient,
    rpc: LspSession,
    epoch: Option<RequestId>,
    init_deadline: Option<Instant>,
    clock: Arc<dyn Fn() -> Instant + Send + Sync>,
    timeout: Duration,
    control: VecDeque<String>,
    documents: VecDeque<Utf16DocumentEvent>,
    deferred: VecDeque<Deferred>,
    pending: BTreeMap<RequestId, Pending>,
    expired: VecDeque<(RequestId, Option<errors::CommandError>)>,
}

impl Default for Utf16Session {
    fn default() -> Self {
        Self::with_clock(Instant::now)
    }
}

impl Utf16Session {
    /// Use one monotonic clock for accepted edits, initialization and admitted requests.
    pub fn with_clock(clock: impl Fn() -> Instant + Send + Sync + 'static) -> Self {
        Self::with_timeout(clock, 3000)
    }
    /// Set the client's `timeout` in milliseconds for initialization and requests.
    pub fn with_timeout(
        clock: impl Fn() -> Instant + Send + Sync + 'static,
        timeout_ms: u32,
    ) -> Self {
        Self::with_extensions(language_server_extensions(), clock, timeout_ms)
    }
    /// Select the current or deprecated bundle before attaching any editors.
    pub fn with_extensions(
        bundle: LanguageServerExtensions,
        clock: impl Fn() -> Instant + Send + Sync + 'static,
        timeout_ms: u32,
    ) -> Self {
        let clock = Arc::new(clock);
        Self {
            bundle,
            client: Utf16LspClient::timed(clock.clone(), bundle.diagnostics_sync_delay().is_some()),
            clock,
            timeout: Duration::from_millis(u64::from(timeout_ms)),
            rpc: LspSession::new(NonZeroUsize::new(LIMIT).unwrap()),
            epoch: None,
            init_deadline: None,
            control: VecDeque::new(),
            documents: VecDeque::new(),
            deferred: VecDeque::new(),
            pending: BTreeMap::new(),
            expired: VecDeque::new(),
        }
    }
    pub fn client(&self) -> &Utf16LspClient {
        &self.client
    }
    pub fn state(&self) -> LspState {
        self.rpc.state()
    }
    /// Send the returned initialize body immediately on the new transport. Replacing a transport
    /// drops its queued and outstanding work, but retains accepted drafts and the ID sequence.
    pub fn connect(
        &mut self,
        params: Map<String, Value>,
    ) -> Result<(RequestId, String), SessionError> {
        let (id, message) = if self.rpc.state() == LspState::New {
            self.rpc.initialize(params)?
        } else {
            self.disconnect();
            self.rpc.reconnect(params)?
        };
        self.client.connecting()?;
        self.epoch = Some(id);
        self.init_deadline = Some(self.request_deadline());
        Ok((id, Value::from(message).to_string()))
    }
    pub fn disconnect(&mut self) {
        self.rpc.close();
        self.client.disconnected();
        self.epoch = None;
        self.init_deadline = None;
        self.pending.clear();
        self.deferred.clear();
        self.control.clear();
        self.documents.clear();
        self.expired.clear();
    }
    fn request_deadline(&self) -> Instant {
        (self.clock)() + self.timeout
    }
    pub fn next_deadline(&self) -> Option<Instant> {
        self.pending
            .values()
            .map(|p| p.deadline)
            .chain(self.init_deadline)
            .chain(self.client.sync_deadline())
            .chain(self.client.signature_deadline())
            .min()
    }
    pub fn command(
        &mut self,
        source: Utf16DocumentId,
        command: SessionCommand,
    ) -> Result<(), RpcError> {
        let manual = match &command {
            SessionCommand::Overlay {
                token,
                command: OverlayCommand::Signature(_),
            } => Some((source.clone(), *token)),
            _ => None,
        };
        self.defer(Deferred::Command(source, command))?;
        if let Some((id, token)) = manual {
            self.client.cancel_signature_timer(&id, token);
        }
        Ok(())
    }
    /// Route accepted typing and explicit selection updates from the attached view to
    /// signature help. Call after initialization. The host supplies a live authorization
    /// token and the current displayed signature. Reinstall after reconnect or token change.
    pub fn watch_signature(
        &self,
        source: &Utf16DocumentId,
        token: u64,
        host: &impl Utf16SessionHost,
    ) -> bool {
        host.overlay_allowed(source, token)
            && self
                .client
                .watch_signature(source, token, host.signature(source))
    }
    /// Stop capturing updates and drop any unsent start or debounce. Revoke the
    /// host token as well to prevent the delivery of an already admitted reply.
    pub fn unwatch_signature(&self, source: &Utf16DocumentId) {
        self.client.unwatch_signature(source);
    }
    /// Stage a lossless notification in the same FIFO as commands. Do not decode its string values.
    pub fn notify(&mut self, method: &str, params_json: &str) -> Result<(), RpcError> {
        let raw: &serde_json::value::RawValue =
            serde_json::from_str(params_json).map_err(|_| RpcError::InvalidJson)?;
        if method.is_empty() || !raw.get().starts_with(['{', '[']) {
            return Err(RpcError::InvalidMessage("notification"));
        }
        self.defer(Deferred::Notification(format!(
            r#"{{"jsonrpc":"2.0","method":{},"params":{}}}"#,
            Value::from(method),
            raw.get()
        )))
    }
    fn defer(&mut self, item: Deferred) -> Result<(), RpcError> {
        if self.epoch.is_none() {
            return Err(RpcError::InvalidSessionState);
        }
        if self.deferred.len() == LIMIT {
            return Err(RpcError::PendingLimit);
        }
        self.deferred.push_back(item);
        Ok(())
    }
    fn expire(&mut self) -> Result<(), RpcError> {
        let now = (self.clock)();
        if self.init_deadline.is_some_and(|t| t <= now) {
            let id = self.epoch.expect("active handshake");
            self.disconnect();
            self.expired.push_back((id, None));
        }
        for id in self
            .pending
            .iter()
            .filter(|(_, p)| p.deadline <= now)
            .map(|(id, _)| *id)
            .collect::<Vec<_>>()
        {
            self.rpc.abort(id)?;
            let dialog = self
                .pending
                .remove(&id)
                .and_then(|p| p.request.error_dialog(&p.source));
            self.expired.push_back((id, dialog));
        }
        Ok(())
    }
    /// Process timeouts and due document sync without taking a message or issuing a request.
    pub fn tick(&mut self) -> Result<(), SessionError> {
        self.expire()?;
        let now = (self.clock)();
        self.client.fire_signature_timers(now);
        self.documents.extend(self.client.take_due(now)?);
        Ok(())
    }

    /// Like `poll`, but also present stock command timeout dialogs in the authorized editor.
    pub fn poll_with_host(
        &mut self,
        host: &mut impl Utf16SessionHost,
    ) -> Result<SessionPoll, SessionError> {
        self.tick()?;
        if let Some((id, dialog)) = self.expired.pop_front() {
            if let Some(dialog) = dialog {
                dialog.show(&self.client, host, "Request timed out")?;
            }
            return Ok(SessionPoll::TimedOut(id));
        }
        self.poll_ready(host)
    }

    /// Take at most one wire message. A request's timeout starts here, not while it waits
    /// for initialization or writer capacity. On send failure disconnect; never replay the body.
    pub fn poll(&mut self, host: &impl Utf16SessionHost) -> Result<SessionPoll, SessionError> {
        self.tick()?;
        if let Some((id, _)) = self.expired.pop_front() {
            return Ok(SessionPoll::TimedOut(id));
        }
        self.poll_ready(host)
    }

    fn poll_ready(&mut self, host: &impl Utf16SessionHost) -> Result<SessionPoll, SessionError> {
        if let Some(body) = self
            .control
            .pop_front()
            .or_else(|| self.documents.pop_front().map(|event| event.to_json()))
        {
            return Ok(SessionPoll::Send(body));
        }
        if self.rpc.state() != LspState::Ready {
            return Ok(SessionPoll::Idle);
        }
        // Autocomplete aborts the query receipt on a reset. Send cancellation once,
        // without releasing the ID or treating ordinary typing as a reset.
        for (&id, p) in &self.pending {
            if let Prepared::Completion(token, q, _) = &p.request
                && (q.aborted() || !host.overlay_allowed(&p.source, *token))
                && let Some(cancel) = self.rpc.cancel(id)?
            {
                return Ok(SessionPoll::Send(Value::from(cancel).to_string()));
            }
        }
        if let Some(Deferred::Command(_, cmd)) = self.deferred.front()
            && let Some(capability) = cmd.capability()
            && !self
                .rpc
                .server_capabilities()
                .and_then(|caps| caps.get(capability))
                .is_some_and(|cap| *cap == true || cap.is_object())
        {
            self.deferred.pop_front();
            return Ok(SessionPoll::Declined);
        }
        let automatic = self.deferred.is_empty() && self.client.signature_ready();
        if matches!(
            self.deferred.front(),
            Some(Deferred::Command(..) | Deferred::Completion(..))
        ) || automatic
        {
            if self.pending.len() == LIMIT {
                return Ok(SessionPoll::Idle);
            }
            self.documents.extend(self.client.flush()?);
            if let Some(event) = self.documents.pop_front() {
                return Ok(SessionPoll::Send(event.to_json()));
            }
        }
        if automatic {
            let Some((source, token, start)) = self.client.take_signature() else {
                return Ok(SessionPoll::Idle);
            };
            if !host.overlay_allowed(&source, token)
                || !host
                    .view(source.uri())
                    .and_then(|v| self.client.document_id(v))
                    .is_some_and(|id| id.same_lifetime(&source))
            {
                return Ok(SessionPoll::Declined);
            }
            let Some(request) = self.client.with_workspace(|ws| start.prepare(ws))? else {
                return Ok(SessionPoll::Declined);
            };
            return self.admit(
                source,
                Prepared::Overlay(token, Box::new(overlays::Request::Signature(request))),
            );
        }
        match self.deferred.pop_front() {
            None => Ok(SessionPoll::Idle),
            Some(Deferred::Notification(body)) => Ok(SessionPoll::Send(body)),
            Some(Deferred::Completion(source, token, trigger, query)) => {
                let receipt = query.receipt();
                if query.aborted()
                    || !host.overlay_allowed(&source, token)
                    || !host.view(source.uri()).is_some_and(|view| {
                        self.client
                            .document_id(view)
                            .is_some_and(|id| id.same_lifetime(&source))
                            && view.state().text() == receipt.state().text()
                    })
                {
                    return Ok(SessionPoll::Declined);
                }
                let Some(request) = self.client.with_workspace(|ws| {
                    super::features::completion_request_utf16(
                        ws,
                        &source,
                        receipt.state(),
                        receipt.position(),
                        trigger,
                    )
                })?
                else {
                    return Ok(SessionPoll::Declined);
                };
                self.admit(
                    source,
                    Prepared::Completion(token, query, Box::new(request)),
                )
            }
            Some(Deferred::Command(source, command)) => {
                let Some(request) = command.prepare(&self.client, &source, host)? else {
                    return Ok(SessionPoll::Declined);
                };
                self.admit(source, request)
            }
        }
    }

    fn admit(
        &mut self,
        source: Utf16DocumentId,
        request: Prepared,
    ) -> Result<SessionPoll, SessionError> {
        let (method, params) = request.wire();
        let (id, _) = self.rpc.request(method, None)?;
        self.pending.insert(
            id,
            Pending {
                source,
                request,
                deadline: self.request_deadline(),
            },
        );
        Ok(SessionPoll::Send(format!(
            r#"{{"jsonrpc":"2.0","id":{},"method":"{method}","params":{params}}}"#,
            id.get()
        )))
    }

    /// Route one complete, transport-size-limited peer body. Old transports, unknown IDs,
    /// duplicates and late replies are inert. A current command never delegates ID matching.
    pub fn receive(
        &mut self,
        epoch: RequestId,
        body: &[u8],
        host: &mut impl Utf16SessionHost,
    ) -> Result<SessionDelivery, SessionError> {
        self.receive_with_handlers(epoch, body, host, &mut self.notification_config())
    }

    /// Route one complete body with a host's ordered handler configuration.
    /// Start with `notification_config` to retain this bundle's diagnostics handler.
    pub fn receive_with_handlers(
        &mut self,
        epoch: RequestId,
        body: &[u8],
        host: &mut impl Utf16SessionHost,
        handlers: &mut Utf16NotificationConfig<'_>,
    ) -> Result<SessionDelivery, SessionError> {
        self.tick()?;
        if self.epoch != Some(epoch) {
            return Ok(SessionDelivery::Ignored);
        }
        let (mut message, payload) = match RpcMessage::session_payload(body)? {
            Some((msg, raw)) => (msg, Some(raw)),
            None => (RpcMessage::from_json(body)?, None),
        };
        if let RpcMessage::Response { id, outcome } = &mut message {
            let Some(id) = RequestId::from_response(id.as_ref()) else {
                return Ok(SessionDelivery::Ignored);
            };
            if self.rpc.state() == LspState::Initializing(id) {
                if let Some(RawPayload::Result(raw)) = payload {
                    let Ok(result) = serde_json::from_str(raw) else {
                        self.disconnect();
                        return Err(RpcError::InvalidInitializeResult.into());
                    };
                    *outcome = Ok(result);
                }
            } else if !self.pending.contains_key(&id) {
                return Ok(SessionDelivery::Ignored);
            }
        }
        if matches!(message, RpcMessage::Request { .. }) && self.control.len() >= LIMIT {
            return Err(RpcError::PendingLimit.into());
        }
        let event = match self.rpc.receive_stock(message, |reply| {
            self.control.push_back(Value::from(reply).to_string())
        }) {
            Ok(event) => event,
            Err(e) => {
                if self.rpc.state() == LspState::Failed {
                    self.disconnect()
                }
                return Err(e.into());
            }
        };
        match event {
            Some(LspEvent::Initialized(initialized)) => {
                self.init_deadline = None;
                if let Err(e) = self
                    .client
                    .connected(self.rpc.server_capabilities().unwrap())
                {
                    self.disconnect();
                    return Err(e.into());
                }
                self.control.push_back(Value::from(initialized).to_string());
                self.documents.extend(self.client.flush()?);
                Ok(SessionDelivery::Ready)
            }
            Some(LspEvent::Resolution(res)) => {
                let pending = self.pending.remove(&res.id);
                if res.cancel_requested {
                    return Ok(SessionDelivery::Command {
                        id: res.id,
                        applied: false,
                    });
                }
                if let Err(error) = res.outcome {
                    if error.code == -32800
                        && pending
                            .as_ref()
                            .is_some_and(|p| matches!(p.request, Prepared::Completion(..)))
                    {
                        return Ok(SessionDelivery::Command {
                            id: res.id,
                            applied: false,
                        });
                    }
                    if self.rpc.state() == LspState::Failed {
                        self.disconnect()
                    }
                    if let Some(dialog) = pending.and_then(|p| p.request.error_dialog(&p.source)) {
                        dialog.show(
                            &self.client,
                            host,
                            if error.message.is_empty() {
                                "[object Object]"
                            } else {
                                &error.message
                            },
                        )?;
                    }
                    return Ok(SessionDelivery::Rejected { id: res.id, error });
                }
                let Some(RawPayload::Result(result)) = payload else {
                    return Err(RpcError::InvalidMessage("result").into());
                };
                let pending = pending.expect("matched feature request");
                let delivery =
                    match pending
                        .request
                        .deliver(self, res.id, &pending.source, result, host)
                    {
                        Err(SessionError::Feature(FeatureError::StaleResponse { .. })) => {
                            SessionDelivery::Command {
                                id: res.id,
                                applied: false,
                            }
                        }
                        other => other?,
                    };
                if matches!(delivery, SessionDelivery::Command { applied: true, .. }) {
                    self.client
                        .signature_shown(&pending.source, host.signature(&pending.source));
                }
                Ok(delivery)
            }
            Some(LspEvent::Message(RpcMessage::Notification { method, params })) => {
                let params_json = if let Some(RawPayload::Notification(raw)) = payload {
                    Some(raw.into())
                } else {
                    params.map(|p| p.to_string())
                };
                self.route_notification(host, handlers, &method, params_json.as_deref())?;
                Ok(SessionDelivery::Notification {
                    method,
                    params_json,
                })
            }
            _ => Ok(SessionDelivery::Ignored),
        }
    }

    /// Activate a retained host row control only while its panel is still mounted.
    /// True means applied or queued for a host display decision.
    pub fn activate_reference_row(
        &self,
        source: &Utf16DocumentId,
        panel_id: crate::view::utf16::panels::PanelId,
        index: usize,
        host: &mut impl Utf16SessionHost,
    ) -> Result<bool, SessionError> {
        let Some(view) = command::authorized_view(&self.client, source, host) else {
            return Ok(false);
        };
        let Some(panel) = super::references::get_reference_panel_utf16(view)
            .filter(|p| p.id() == panel_id && index < p.entries().len())
        else {
            return Ok(false);
        };
        if let Some(plan) = panel.select_row(view.state(), index) {
            view.dispatch(&[plan.as_spec()])?;
        }
        if !super::references::get_reference_panel_utf16(view)
            .is_some_and(|p| p.id() == panel_id && p.selected_index() == index)
        {
            return Ok(false);
        }
        self.activate_reference(source, host)
    }

    /// Recheck the selected row of the current References panel. For a deferred
    /// cross-file display, return true when the host queue receives its receipt.
    pub fn activate_reference(
        &self,
        source: &Utf16DocumentId,
        host: &mut impl Utf16SessionHost,
    ) -> Result<bool, SessionError> {
        self.display_reference(source, host)
    }
}
