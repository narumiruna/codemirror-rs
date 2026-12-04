//! Native signature help based on `@codemirror/lsp-client` 6.3.1.
//! See `docs/licenses/codemirror-lsp-client.txt`.
//!
//! The host owns debounce and RPC. Sync the document and send its notifications
//! before sending a request. Match the RPC ID and use the same workspace to
//! resolve. This module does not send requests or render server text.
//!
//! For byte text, attached editors invalidate older replies when a new request
//! starts or a selection is set. Without an attachment, the host does this.
//! For lossless text, use [`signature_request_utf16`] and record accepted view
//! updates with [`super::Utf16DocumentWorkspace::record_view_update`]. Each
//! open lifetime tracks one editor's pending request and shown anchors.

use std::{fmt, ops::Range, sync::Arc};

use serde_json::{Value, json};

use super::{
    DocumentWorkspace, LspError,
    anchors::{AnchorKind, DraftAnchor},
    features::{FeatureError, PositionLines},
};

mod data;
mod utf16;

use data::SignatureData;
pub use data::{SignatureInformation, SignatureParameter};
pub use utf16::{
    Utf16ServerSignatureHelp, Utf16SignatureContext, Utf16SignatureDocumentation,
    Utf16SignatureEffect, Utf16SignatureInformation, Utf16SignatureParameter,
    Utf16SignatureParameterLabel, Utf16SignaturePlan, Utf16SignatureRequest,
    Utf16SignatureScheduler, Utf16SignatureStart, Utf16SignatureTrigger, signature_request_utf16,
};

const METHOD: &str = "textDocument/signatureHelp";
const CAPABILITY: &str = "signatureHelpProvider";

/// Signature help commands that a host can bind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignatureCommand {
    Show,
    Previous,
    Next,
}

/// The upstream default bindings. This does not register keys with a host.
pub const SIGNATURE_KEYMAP: [(&str, SignatureCommand); 3] = [
    ("Mod-Shift-Space", SignatureCommand::Show),
    ("Mod-Shift-ArrowUp", SignatureCommand::Previous),
    ("Mod-Shift-ArrowDown", SignatureCommand::Next),
];

/// The reason for a signature help request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SignatureTrigger {
    Invoked,
    Character(String),
    /// Recheck open signature help after an explicit selection change.
    ContentChange,
}

impl SignatureTrigger {
    /// Find a trigger in fragments inserted by a typing event. Pass the
    /// fragments in document order. The last fragment with a match wins; in
    /// that fragment the last matching configured trigger wins. Retrigger
    /// characters only apply when signature help is open.
    pub fn automatic<'a>(
        inserted: impl IntoIterator<Item = &'a str>,
        active: bool,
        server_capabilities: &Value,
    ) -> Option<Self> {
        let provider = server_capabilities.get(CAPABILITY)?;
        let characters = |key| {
            provider
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|ch| !ch.is_empty())
        };
        let triggers = characters("triggerCharacters")
            .chain(characters("retriggerCharacters").filter(|_| active))
            .collect::<Vec<_>>();
        let mut selected = None;
        for fragment in inserted {
            if let Some(character) = triggers.iter().rfind(|&&ch| fragment.contains(ch)) {
                selected = Some(*character);
            }
        }
        selected.map(|ch| Self::Character(ch.into()))
    }

    fn context(&self, active: Option<&SignaturePlan>) -> Result<Value, LspError> {
        let mut context = json!({"isRetrigger": active.is_some()});
        context["triggerKind"] = match self {
            Self::Invoked => json!(1),
            Self::Character(ch) if !ch.is_empty() => {
                context["triggerCharacter"] = json!(ch);
                json!(2)
            }
            Self::ContentChange if active.is_some() => json!(3),
            _ => return Err(LspError::InvalidFormat("SignatureHelpContext")),
        };
        if let Some(active) = active {
            context["activeSignatureHelp"] = active.data.wire.clone();
        }
        Ok(context)
    }
}

/// A prepared request tied to the originating document and workspace.
#[derive(Debug)]
pub struct SignatureRequest {
    params: Value,
    trigger: SignatureTrigger,
    location: SignatureLocation,
}

/// Prepare a signature help request from a synchronized document. Pass the
/// currently displayed plan, if any, to send the server its prior response.
/// Use stored lines for explicitly indexed attached documents. Otherwise use
/// protocol line endings. For an attached editor, successful preparation
/// invalidates older pending signature replies for that editor. It does not
/// close the displayed tooltip or send RPC cancellation. Prepare when ready to
/// send. The host checks the capability and matches the RPC ID.
/// The upstream debounce for a `ContentChange` request is 250 milliseconds.
pub fn signature_request(
    workspace: &DocumentWorkspace,
    uri: &str,
    byte_offset: usize,
    trigger: SignatureTrigger,
    active: Option<&SignaturePlan>,
) -> Result<SignatureRequest, FeatureError> {
    let file = workspace
        .file(uri)
        .ok_or_else(|| LspError::MissingDocument(uri.into()))?;
    if file.has_pending_changes() {
        return Err(FeatureError::UnsyncedDocument(uri.into()));
    }
    if let Some(active) = active {
        active.location.check_uri(workspace, uri)?;
    }
    let position = PositionLines::AttachedText
        .for_file(file)
        .index(file.synced())
        .position(byte_offset)?;
    let params = json!({
        "textDocument": {"uri": uri},
        "position": {"line": position.line, "character": position.character},
        "context": trigger.context(active)?,
    });
    let location = SignatureLocation {
        uri: uri.into(),
        version: file.version(),
        anchor: file.track_draft_anchor(byte_offset, AnchorKind::Request),
    };
    Ok(SignatureRequest {
        params,
        trigger,
        location,
    })
}

impl SignatureRequest {
    pub fn method(&self) -> &'static str {
        METHOD
    }

    pub fn capability(&self) -> &'static str {
        CAPABILITY
    }

    pub fn params(&self) -> &Value {
        &self.params
    }

    pub fn version(&self) -> i32 {
        self.location.version
    }

    /// Compare the result with the plan currently shown by the host, if any.
    /// The current overload may have changed since the request was prepared.
    /// Return `StaleResponse` if the attached editor started a newer request
    /// or explicitly set a selection, even at the same position. Leave the
    /// current tooltip unchanged on a stale reply. The host discards canceled
    /// replies and handles supersession for unattached documents.
    pub fn resolve(
        &self,
        workspace: &DocumentWorkspace,
        result: &Value,
        current: Option<&SignaturePlan>,
    ) -> Result<SignatureEffect, FeatureError> {
        let anchor = self.location.anchor(workspace)?;
        if let Some(current) = current {
            current.location.check_uri(workspace, &self.location.uri)?;
        }
        let Some((data, active)) = SignatureData::parse(result)? else {
            return Ok(if current.is_some() {
                SignatureEffect::Clear
            } else {
                SignatureEffect::Keep
            });
        };
        let (location, active) =
            if let Some(current) = current.filter(|current| current.data.same_labels(&data)) {
                let Some(active) = same_label_update(
                    active,
                    current.active,
                    self.trigger == SignatureTrigger::ContentChange,
                    |n| current.data.parameter_index(n) == data.parameter_index(n),
                ) else {
                    return Ok(SignatureEffect::Keep);
                };
                (current.location.clone(), active)
            } else {
                let file = workspace
                    .file(&self.location.uri)
                    .expect("the request anchor's file is open");
                (
                    SignatureLocation {
                        anchor: file.track_draft_anchor(anchor, AnchorKind::Tooltip),
                        ..self.location.clone()
                    },
                    active,
                )
            };
        Ok(SignatureEffect::Show(SignaturePlan {
            location,
            version: self.version(),
            data: Arc::new(data),
            active,
        }))
    }
}

/// The host action for a resolved signature help request.
#[derive(Debug)]
pub enum SignatureEffect {
    Keep,
    Clear,
    Show(SignaturePlan),
}

/// One immutable display plan. Labels and documentation are inert server data.
#[derive(Clone, Debug)]
pub struct SignaturePlan {
    location: SignatureLocation,
    version: i32,
    data: Arc<SignatureData>,
    active: usize,
}

impl SignaturePlan {
    pub fn uri(&self) -> &str {
        &self.location.uri
    }

    /// The synchronized version from which this plan's response was obtained.
    pub fn version(&self) -> i32 {
        self.version
    }

    /// The tooltip anchor as a byte offset in the current draft. Each accepted
    /// transaction maps the previous position. Keep the anchor before an
    /// insertion at that position, or move it to the start of an edit that
    /// covers it. A closed file or disconnected client makes the plan stale.
    pub fn anchor(&self, workspace: &DocumentWorkspace) -> Result<usize, FeatureError> {
        self.location.anchor(workspace)
    }

    pub fn signatures(&self) -> &[SignatureInformation] {
        &self.data.signatures
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn signature(&self) -> &SignatureInformation {
        &self.data.signatures[self.active]
    }

    pub fn active_parameter(&self) -> Option<&SignatureParameter> {
        self.signature()
            .parameters
            .get(self.data.parameter_index(self.active)?)
    }

    pub fn highlight(&self) -> Option<Range<usize>> {
        let span = self.active_parameter()?.byte_range.clone()?;
        (span.end != 0).then_some(span)
    }

    /// Advance without wrapping. At the last overload, keep it selected.
    pub fn next_signature(&self) -> Self {
        Self {
            active: (self.active + 1).min(self.data.signatures.len() - 1),
            ..self.clone()
        }
    }

    /// Go back without wrapping. At the first overload, keep it selected.
    pub fn prev_signature(&self) -> Self {
        Self {
            active: self.active.saturating_sub(1),
            ..self.clone()
        }
    }
}

// Upstream compares the parameter index at the chosen overload, not the
// documentation, spans, or the previously displayed overload index.
fn same_label_update(
    server_active: usize,
    shown_active: usize,
    content_change: bool,
    same_parameter: impl FnOnce(usize) -> bool,
) -> Option<usize> {
    let active = if content_change {
        shown_active
    } else {
        server_active
    };
    (!same_parameter(active)).then_some(active)
}

// The LSP fallback also covers an out-of-range index. Upstream expects a
// valid index when given one.
fn active_signature_index(index: Option<usize>, count: usize) -> usize {
    index.filter(|&index| index < count).unwrap_or(0)
}

#[derive(Clone)]
struct SignatureLocation {
    uri: String,
    version: i32,
    anchor: DraftAnchor,
}

impl SignatureLocation {
    fn check_uri(&self, workspace: &DocumentWorkspace, uri: &str) -> Result<(), FeatureError> {
        if self.uri != uri {
            return Err(self.stale(workspace));
        }
        self.anchor(workspace).map(|_| ())
    }

    fn anchor(&self, workspace: &DocumentWorkspace) -> Result<usize, FeatureError> {
        workspace
            .file(&self.uri)
            .and_then(|file| file.draft_anchor_offset(&self.anchor))
            .ok_or_else(|| self.stale(workspace))
    }

    fn stale(&self, workspace: &DocumentWorkspace) -> FeatureError {
        FeatureError::StaleResponse {
            uri: self.uri.clone(),
            requested: self.version,
            current: workspace.file(&self.uri).map(|file| file.version()),
        }
    }
}

impl fmt::Debug for SignatureLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignatureLocation")
            .field("uri", &self.uri)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}
