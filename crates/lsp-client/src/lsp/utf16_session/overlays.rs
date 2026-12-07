//! Resolve authorized overlay commands without decoding wire strings to scalar text.
use super::SessionError;
use crate::{
    lsp::{
        Utf16DocumentId, Utf16LspClient,
        features::{
            Utf16CompletionList, Utf16CompletionRequest, Utf16CompletionTrigger, Utf16Hover,
            Utf16HoverRequest, Utf16ServerCompletionList, completion_request_utf16,
            hover_request_utf16,
        },
        signature::{
            Utf16SignatureEffect, Utf16SignaturePlan, Utf16SignatureRequest, Utf16SignatureTrigger,
            signature_request_utf16,
        },
    },
    view::utf16::EditorView,
};

/// A local UI invocation. Revoke its token if queued work no longer applies
/// (for example, when an edit moves a hovered word before admission).
#[derive(Debug)]
pub enum OverlayCommand {
    /// Offset under the pointer, in the authorized draft's UTF-16 units.
    Hover(usize),
    /// Starts at the primary caret at admission.
    Signature(Utf16SignatureTrigger),
    Completion(Utf16CompletionTrigger),
}

/// Original response text stays in UTF-16 units. Render documentation as
/// untrusted content. A completion result does not authorize an edit:
/// recheck the editor lifetime and selection before preparing a pick.
#[derive(Debug)]
pub enum SessionOverlay {
    Hover(Option<Utf16Hover>),
    Signature(Utf16SignatureEffect),
    Completion(Option<Utf16CompletionList>),
}

pub(super) enum Request {
    Hover(Utf16HoverRequest),
    Signature(Utf16SignatureRequest),
    Completion(Utf16CompletionRequest),
}

impl OverlayCommand {
    pub(super) fn capability(&self) -> &'static str {
        match self {
            Self::Hover(_) => "hoverProvider",
            Self::Signature(_) => "signatureHelpProvider",
            Self::Completion(_) => "completionProvider",
        }
    }
    pub(super) fn prepare(
        self,
        client: &Utf16LspClient,
        id: &Utf16DocumentId,
        view: &EditorView,
        shown: Option<&Utf16SignaturePlan>,
    ) -> Result<Option<Request>, SessionError> {
        let state = view.state();
        let head = state.selection().main().head();
        Ok(client.with_workspace(|ws| match self {
            Self::Hover(at) => hover_request_utf16(ws, id, at).map(|r| r.map(Request::Hover)),
            Self::Signature(trigger) => signature_request_utf16(ws, id, head, trigger, shown)
                .map(|r| r.map(Request::Signature)),
            Self::Completion(trigger) => completion_request_utf16(ws, id, state, head, trigger)
                .map(|r| r.map(Request::Completion)),
        })?)
    }
}
impl Request {
    pub(super) fn wire(&self) -> (&'static str, String) {
        match self {
            Self::Hover(r) => (r.method(), r.params().to_string()),
            Self::Signature(r) => (r.method(), r.params_json()),
            Self::Completion(r) => (r.method(), r.params_json()),
        }
    }
    pub(super) fn resolve(
        self,
        client: &Utf16LspClient,
        raw: &str,
        shown: Option<&Utf16SignaturePlan>,
    ) -> Result<SessionOverlay, SessionError> {
        Ok(match self {
            Self::Hover(r) => {
                SessionOverlay::Hover(client.with_workspace(|ws| r.resolve_from_json(ws, raw))?)
            }
            Self::Signature(r) => SessionOverlay::Signature(
                client.with_workspace(|ws| r.resolve_from_json(ws, raw, shown))?,
            ),
            Self::Completion(r) => {
                let reply = Utf16ServerCompletionList::from_json(raw)?;
                SessionOverlay::Completion(client.with_workspace(|ws| r.resolve(ws, reply))?)
            }
        })
    }
}
