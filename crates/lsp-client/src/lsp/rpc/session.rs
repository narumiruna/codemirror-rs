use std::{
    collections::BTreeMap,
    num::NonZeroUsize,
    sync::{Arc, Weak},
};

use serde_json::{Map, Value, json};

use super::{ResponseError, RpcError, RpcId, RpcMessage};

/// A locally assigned request ID in the positive LSP integer range.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct RequestId(i32);

impl RequestId {
    pub fn get(self) -> i32 {
        self.0
    }

    pub(in crate::lsp) fn from_response(id: Option<&RpcId>) -> Option<Self> {
        match id {
            Some(RpcId::Number(number)) => i32::try_from(*number).ok().map(Self),
            _ => None,
        }
    }
}

impl From<RequestId> for RpcId {
    fn from(id: RequestId) -> Self {
        Self::Number(i64::from(id.get()))
    }
}

/// The terminal reply to one local request.
#[derive(Debug, Eq, PartialEq)]
pub struct RpcResolution {
    pub id: RequestId,
    pub cancel_requested: bool,
    pub outcome: Result<Value, ResponseError>,
}

/// Bounded tracking for requests sent over one connection.
///
/// IDs start at one, increase monotonically, and are never reused by this
/// tracker. The caller sends returned messages and calls [`Self::abort`] on
/// send failure or timeout. The tracker has no clock or event queue.
#[derive(Debug)]
pub struct PendingRequests {
    next_id: Option<i32>,
    max_pending: NonZeroUsize,
    pending: BTreeMap<RequestId, Pending>,
}

#[derive(Debug, Default)]
struct Pending {
    cancelled: bool,
    params: Option<Weak<Value>>,
}

impl PendingRequests {
    pub fn new(max_pending: NonZeroUsize) -> Self {
        Self {
            next_id: Some(1),
            max_pending,
            pending: BTreeMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn request(
        &mut self,
        method: impl Into<String>,
        params: Option<Value>,
    ) -> Result<(RequestId, RpcMessage), RpcError> {
        if self.len() == self.max_pending.get() {
            return Err(RpcError::PendingLimit);
        }
        let id = RequestId(self.next_id.ok_or(RpcError::RequestIdsExhausted)?);
        let message = RpcMessage::request(id.into(), method, params)?;
        self.next_id = id.get().checked_add(1);
        self.pending.insert(id, Pending::default());
        Ok((id, message))
    }

    fn request_with_params(
        &mut self,
        method: impl Into<String>,
        params: Arc<Value>,
    ) -> Result<(RequestId, RpcMessage), RpcError> {
        let identity = Arc::downgrade(&params);
        let (id, message) = self.request(method, Some(Arc::unwrap_or_clone(params)))?;
        self.pending.get_mut(&id).unwrap().params = Some(identity);
        Ok((id, message))
    }

    fn cancel_request(&mut self, params: &Arc<Value>) -> Option<(RequestId, RpcMessage)> {
        let identity = Arc::downgrade(params);
        let (&id, entry) = self.pending.iter_mut().find(|(_, entry)| {
            entry
                .params
                .as_ref()
                .is_some_and(|p| Weak::ptr_eq(p, &identity))
        })?;
        entry.cancelled = true;
        Some((id, cancel_notification(id)))
    }

    /// Settle a request only if its numeric ID matches exactly. Unknown,
    /// duplicate, and late responses do not change the pending set.
    pub fn resolve(
        &mut self,
        id: Option<RpcId>,
        outcome: Result<Value, ResponseError>,
    ) -> Result<RpcResolution, RpcError> {
        if let Some(request) = RequestId::from_response(id.as_ref())
            && let Some(entry) = self.pending.remove(&request)
        {
            return Ok(RpcResolution {
                id: request,
                cancel_requested: entry.cancelled,
                outcome,
            });
        }
        Err(RpcError::UnknownResponse(id))
    }

    /// Request LSP cancellation by ID. As with the pinned client, this does not
    /// settle the request. Send the returned `$/cancelRequest` notification;
    /// repeated calls for the same pending ID return `None`.
    pub fn cancel(&mut self, id: RequestId) -> Result<Option<RpcMessage>, RpcError> {
        let entry = self
            .pending
            .get_mut(&id)
            .ok_or(RpcError::UnknownRequest(id))?;
        if entry.cancelled {
            return Ok(None);
        }
        entry.cancelled = true;
        Ok(Some(cancel_notification(id)))
    }

    /// Stop tracking one request locally. This does not send a message.
    pub fn abort(&mut self, id: RequestId) -> Result<(), RpcError> {
        self.pending
            .remove(&id)
            .map(|_| ())
            .ok_or(RpcError::UnknownRequest(id))
    }

    /// Stop tracking all requests and return their IDs in issuance order.
    pub fn abort_all(&mut self) -> Vec<RequestId> {
        std::mem::take(&mut self.pending).into_keys().collect()
    }
}

fn cancel_notification(id: RequestId) -> RpcMessage {
    RpcMessage::Notification {
        method: "$/cancelRequest".into(),
        params: Some(json!({"id": id.get()})),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LspState {
    New,
    Initializing(RequestId),
    Ready,
    Failed,
    Closed,
}

#[derive(Debug, Eq, PartialEq)]
pub enum LspEvent {
    /// Send this `initialized` notification before sending further traffic.
    Initialized(RpcMessage),
    /// A feature response or a peer error in response to `initialize`.
    Resolution(RpcResolution),
    /// A peer request or notification for the caller to handle.
    Message(RpcMessage),
}

/// Client-side initialization and request tracking for a single LSP connection.
///
/// Like `@codemirror/lsp-client` 6.3.1, this sends `initialize` first, retains
/// server capabilities, and produces `initialized` with empty params before
/// normal traffic. Calls before readiness return an error instead of queuing.
/// The caller supplies initialize params and capabilities and owns I/O,
/// feature dispatch, and shutdown. Use [`Self::receive_stock`] for the
/// pinned client's default reply to server requests.
#[derive(Debug)]
pub struct LspSession {
    pending: PendingRequests,
    state: LspState,
    server_capabilities: Option<Value>,
}

impl LspSession {
    pub fn new(max_pending: NonZeroUsize) -> Self {
        Self {
            pending: PendingRequests::new(max_pending),
            state: LspState::New,
            server_capabilities: None,
        }
    }

    pub fn state(&self) -> LspState {
        self.state
    }

    pub fn server_capabilities(&self) -> Option<&Value> {
        self.server_capabilities.as_ref()
    }

    pub fn initialize(
        &mut self,
        params: Map<String, Value>,
    ) -> Result<(RequestId, RpcMessage), RpcError> {
        if self.state != LspState::New {
            return Err(RpcError::InvalidSessionState);
        }
        self.begin_initialize(params)
    }

    /// Start the handshake for a replacement connection after
    /// [`Self::close`]. Keep the request ID sequence for this client, but do
    /// not revive requests or capabilities from the previous connection.
    /// The host must detach its old transport before reconnecting.
    pub fn reconnect(
        &mut self,
        params: Map<String, Value>,
    ) -> Result<(RequestId, RpcMessage), RpcError> {
        if self.state != LspState::Closed {
            return Err(RpcError::InvalidSessionState);
        }
        self.begin_initialize(params)
    }

    fn begin_initialize(
        &mut self,
        params: Map<String, Value>,
    ) -> Result<(RequestId, RpcMessage), RpcError> {
        let (id, message) = self
            .pending
            .request("initialize", Some(Value::Object(params)))?;
        self.state = LspState::Initializing(id);
        Ok((id, message))
    }

    pub fn request(
        &mut self,
        method: impl Into<String>,
        params: Option<Value>,
    ) -> Result<(RequestId, RpcMessage), RpcError> {
        self.require_ready()?;
        self.pending.request(method, params)
    }

    /// Admit a custom request whose object or array parameters have a local identity.
    /// Send the returned message. Retain a clone of the `Arc` to cancel by identity.
    pub fn request_with_params(
        &mut self,
        method: impl Into<String>,
        params: Arc<Value>,
    ) -> Result<(RequestId, RpcMessage), RpcError> {
        self.require_ready()?;
        self.pending.request_with_params(method, params)
    }

    /// `cancelRequest(params)`: notify for the first admitted request with the same
    /// parameter object. Each call may notify, but only a reply or timeout settles it.
    pub fn cancel_request(&mut self, params: &Arc<Value>) -> Option<(RequestId, RpcMessage)> {
        self.pending.cancel_request(params)
    }

    pub fn notification(
        &self,
        method: impl Into<String>,
        params: Option<Value>,
    ) -> Result<RpcMessage, RpcError> {
        self.require_ready()?;
        RpcMessage::notification(method, params)
    }

    pub fn cancel(&mut self, id: RequestId) -> Result<Option<RpcMessage>, RpcError> {
        self.require_ready()?;
        self.pending.cancel(id)
    }

    /// Stop tracking a request locally, including an initialization that could
    /// not be sent or that reached its deadline.
    pub fn abort(&mut self, id: RequestId) -> Result<(), RpcError> {
        self.pending.abort(id)?;
        if self.state == LspState::Initializing(id) {
            self.state = LspState::Failed;
        }
        Ok(())
    }

    /// Release pending requests and capabilities on disconnect. Use
    /// [`Self::reconnect`] to start a new handshake with the same ID sequence.
    pub fn close(&mut self) -> Vec<RequestId> {
        self.state = LspState::Closed;
        self.server_capabilities = None;
        self.pending.abort_all()
    }

    /// Handle one validated message from the peer.
    pub fn receive(&mut self, message: RpcMessage) -> Result<LspEvent, RpcError> {
        if !matches!(self.state, LspState::Initializing(_) | LspState::Ready) {
            return Err(RpcError::InvalidSessionState);
        }
        let RpcMessage::Response { id, outcome } = message else {
            return Ok(LspEvent::Message(message));
        };
        let resolution = self.pending.resolve(id, outcome)?;
        if self.state != LspState::Initializing(resolution.id) {
            return Ok(LspEvent::Resolution(resolution));
        }
        self.state = LspState::Failed;
        let RpcResolution {
            outcome: Ok(result),
            ..
        } = resolution
        else {
            return Ok(LspEvent::Resolution(resolution));
        };
        let Value::Object(mut result) = result else {
            return Err(RpcError::InvalidInitializeResult);
        };
        let Some(capabilities @ Value::Object(_)) = result.remove("capabilities") else {
            return Err(RpcError::InvalidInitializeResult);
        };
        self.server_capabilities = Some(capabilities);
        self.state = LspState::Ready;
        Ok(LspEvent::Initialized(RpcMessage::Notification {
            method: "initialized".into(),
            params: Some(json!({})),
        }))
    }

    /// Handle a validated peer message with the pinned client's request
    /// policy. For a peer request, give the host its error response and
    /// return `None`. Keep the ID, including its JSON type. The request
    /// does not use or settle a pending slot. Return other events as in
    /// [`Self::receive`]. This method does not send the response.
    pub fn receive_stock(
        &mut self,
        message: RpcMessage,
        reply: impl FnOnce(RpcMessage),
    ) -> Result<Option<LspEvent>, RpcError> {
        let event = self.receive(message)?;
        if let LspEvent::Message(RpcMessage::Request { id, .. }) = event {
            reply(RpcMessage::Response {
                id: Some(id),
                outcome: Err(ResponseError {
                    code: -32601,
                    message: "Method not implemented".into(),
                    data: None,
                }),
            });
            Ok(None)
        } else {
            Ok(Some(event))
        }
    }

    pub(in crate::lsp) fn require_ready(&self) -> Result<(), RpcError> {
        if self.state == LspState::Ready {
            Ok(())
        } else {
            Err(RpcError::InvalidSessionState)
        }
    }
}
