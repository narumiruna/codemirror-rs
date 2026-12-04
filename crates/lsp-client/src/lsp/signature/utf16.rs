//! Lossless signature help for one host-driven editor per open document.
//!
//! The host checks capabilities, drives [`Utf16SignatureScheduler`] with its
//! clock, sends sync events before RPC, and matches RPC replies.
//! It also renders or dismisses plans. This module decodes protocol JSON,
//! not HTML. It does not install extensions or send or cancel requests.

use std::{ops::Range, sync::Arc};

use codemirror_view::view::utf16::tooltips::Tooltip;

use super::{CAPABILITY, METHOD, active_signature_index, same_label_update};
use crate::lsp::{
    LspError, Position, Utf16DocumentId, Utf16DocumentWorkspace, Utf16WorkspaceFile,
    anchors::{AnchorKind, DraftAnchor},
    features::FeatureError,
    position::unit_position,
};

mod schedule;
mod wire;

pub use schedule::{Utf16SignatureScheduler, Utf16SignatureStart};

/// An inert `string | MarkupContent`. A raw string is plain text for
/// signature help (unlike a legacy hover string). Keep the wire forms distinct
/// so a retrigger can send the previous response, not the displayed text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Utf16SignatureDocumentation {
    String(Vec<u16>),
    PlainText(Vec<u16>),
    Markdown(Vec<u16>),
}

/// The original parameter label, not a reconstructed string. Tuple offsets
/// count UTF-16 units in the signature label, with an exclusive end.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Utf16SignatureParameterLabel {
    String(Vec<u16>),
    Offsets(Range<usize>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16SignatureParameter {
    pub label: Utf16SignatureParameterLabel,
    pub documentation: Option<Utf16SignatureDocumentation>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16SignatureInformation {
    pub label: Vec<u16>,
    pub documentation: Option<Utf16SignatureDocumentation>,
    /// `None` means the server did not supply a parameter list.
    pub parameters: Option<Vec<Utf16SignatureParameter>>,
    pub active_parameter: Option<usize>,
}

/// A typed server reply, in server order, with unmodified code units and
/// indices. This represents known LSP fields, not arbitrary JSON or the
/// difference between null and omitted optional fields. Use
/// [`Utf16SignatureRequest::resolve_from_json`] to retain the original result
/// object, including unknown properties, for a later retrigger.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16ServerSignatureHelp {
    pub signatures: Vec<Utf16SignatureInformation>,
    pub active_signature: Option<usize>,
    pub active_parameter: Option<usize>,
}

impl Utf16ServerSignatureHelp {
    /// Decode a result object or JSON `null` from original JSON. Positions
    /// in tuple labels count UTF-16 units; planning checks them against the
    /// signature label. Documentation stays inert.
    pub fn from_json(json: &str) -> Result<Option<Self>, LspError> {
        wire::result(json).map(|(help, _)| help)
    }

    fn parameter_index(&self, active: usize) -> Option<usize> {
        self.signatures[active]
            .active_parameter
            .or(self.active_parameter)
    }

    fn validate_spans(&self) -> Result<(), LspError> {
        for signature in &self.signatures {
            for parameter in signature.parameters.iter().flatten() {
                if let Utf16SignatureParameterLabel::Offsets(span) = &parameter.label
                    && (span.start > span.end || span.end > signature.label.len())
                {
                    return Err(LspError::InvalidFormat("ParameterInformation.label"));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Utf16SignatureTrigger {
    Invoked,
    Character(Vec<u16>),
    /// Recheck an open plan after an explicit selection change.
    ContentChange,
}

impl Utf16SignatureTrigger {
    /// Find the stock trigger for a typing update. Pass nonempty inserted
    /// fragments in document order with LF for stored breaks. The last fragment
    /// with a match wins; in that fragment, the last configured match wins.
    /// Retriggers are appended only when a tooltip is shown. Ignore invalid
    /// empty triggers. All other matches are exact UTF-16 substring matches.
    pub fn automatic<'a>(
        inserted: impl IntoIterator<Item = &'a [u16]>,
        active: bool,
        trigger_characters: &[Vec<u16>],
        retrigger_characters: &[Vec<u16>],
    ) -> Option<Self> {
        let retrigger = if active { retrigger_characters } else { &[] };
        let mut selected = None;
        for fragment in inserted {
            if let Some(character) = trigger_characters.iter().chain(retrigger).rfind(|ch| {
                !ch.is_empty()
                    && fragment
                        .windows(ch.len())
                        .any(|window| window == ch.as_slice())
            }) {
                selected = Some(character);
            }
        }
        selected.cloned().map(Self::Character)
    }

    /// The LSP `SignatureHelpTriggerKind` value.
    pub fn kind(&self) -> u8 {
        match self {
            Self::Invoked => 1,
            Self::Character(_) => 2,
            Self::ContentChange => 3,
        }
    }
}

#[derive(Debug)]
struct ReplyData {
    help: Utf16ServerSignatureHelp,
    raw: Option<Box<str>>,
}

/// Typed LSP context. It keeps the original response data after an overload
/// change or a Keep outcome, rather than rewriting its active indices.
#[derive(Debug)]
pub struct Utf16SignatureContext {
    trigger: Utf16SignatureTrigger,
    active_signature_help: Option<Arc<ReplyData>>,
}

impl Utf16SignatureContext {
    pub fn trigger(&self) -> &Utf16SignatureTrigger {
        &self.trigger
    }

    pub fn is_retrigger(&self) -> bool {
        self.active_signature_help.is_some()
    }

    pub fn active_signature_help(&self) -> Option<&Utf16ServerSignatureHelp> {
        self.active_signature_help.as_ref().map(|data| &data.help)
    }
}

/// Typed request for one synchronized document and open lifetime.
#[derive(Debug)]
pub struct Utf16SignatureRequest {
    id: Utf16DocumentId,
    version: i32,
    source_offset: usize,
    position: Position,
    context: Utf16SignatureContext,
    anchor: DraftAnchor,
}

/// Prepare a request when ready to send. Use the exact UTF-16 offset on the
/// stored lines, including inside a surrogate pair; return `None` past EOF.
/// Flush pending changes first. Pass the currently displayed plan, if any.
/// It must belong to this open lifetime. Content changes require a plan and
/// character triggers cannot be empty. Successful preparation supersedes the
/// previous request for this document but does not change the shown plan.
/// The host checks the capability and owns RPC and rendering. Use
/// [`Utf16SignatureScheduler`] for the stock selection and typing policy.
pub fn signature_request_utf16(
    workspace: &Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    source_offset: usize,
    trigger: Utf16SignatureTrigger,
    current: Option<&Utf16SignaturePlan>,
) -> Result<Option<Utf16SignatureRequest>, FeatureError> {
    let file = workspace
        .file(id)
        .ok_or_else(|| LspError::MissingDocument(id.uri().into()))?;
    if file.has_pending_changes() {
        return Err(FeatureError::UnsyncedDocument(id.uri().into()));
    }
    let Some(position) = unit_position(file.synced(), source_offset)? else {
        return Ok(None);
    };
    if matches!(&trigger, Utf16SignatureTrigger::Character(ch) if ch.is_empty())
        || (trigger == Utf16SignatureTrigger::ContentChange && current.is_none())
    {
        return Err(LspError::InvalidFormat("SignatureHelpContext").into());
    }
    if let Some(current) = current {
        current.anchor_in(workspace, file)?;
    }
    Ok(Some(Utf16SignatureRequest {
        id: id.clone(),
        version: file.version(),
        source_offset,
        position,
        context: Utf16SignatureContext {
            trigger,
            active_signature_help: current.map(|plan| Arc::clone(&plan.data)),
        },
        anchor: file
            .signature_anchors
            .track(source_offset, AnchorKind::Request, true),
    }))
}

impl Utf16SignatureRequest {
    pub fn method(&self) -> &'static str {
        METHOD
    }

    pub fn capability(&self) -> &'static str {
        CAPABILITY
    }

    pub fn uri(&self) -> &str {
        self.id.uri()
    }

    pub fn position(&self) -> Position {
        self.position
    }

    pub fn version(&self) -> i32 {
        self.version
    }

    /// The original UTF-16 offset, before later edits.
    pub fn source_offset(&self) -> usize {
        self.source_offset
    }

    pub fn context(&self) -> &Utf16SignatureContext {
        &self.context
    }

    /// Resolve the matching reply against the currently displayed plan, not
    /// necessarily the plan sent in the context. A superseded request, a
    /// selection reset, a closed document, or a wrong workspace gives
    /// `StaleResponse`, including for empty replies. Accepted text edits and
    /// syncs do not invalidate the request; they map its anchor. Malformed
    /// tuple spans are rejected rather than clamped like JavaScript slices.
    pub fn resolve(
        self,
        workspace: &Utf16DocumentWorkspace,
        reply: Option<Utf16ServerSignatureHelp>,
        current: Option<&Utf16SignaturePlan>,
    ) -> Result<Utf16SignatureEffect, FeatureError> {
        self.resolve_decoded(workspace, current, || {
            Ok(reply.map(|help| ReplyData { help, raw: None }))
        })
    }

    /// Resolve a matching original JSON result, without decoding its strings
    /// to scalar text. A new displayed plan retains the complete result for
    /// later [`Self::params_json`] calls. Reject stale requests before decoding
    /// the result, just as the typed resolver rejects stale replies.
    pub fn resolve_from_json(
        self,
        workspace: &Utf16DocumentWorkspace,
        reply_json: &str,
        current: Option<&Utf16SignaturePlan>,
    ) -> Result<Utf16SignatureEffect, FeatureError> {
        self.resolve_decoded(workspace, current, || {
            let (help, raw) = wire::result(reply_json)?;
            Ok(help.map(|help| ReplyData {
                help,
                raw: Some(raw.into()),
            }))
        })
    }

    fn resolve_decoded(
        self,
        workspace: &Utf16DocumentWorkspace,
        current: Option<&Utf16SignaturePlan>,
        reply: impl FnOnce() -> Result<Option<ReplyData>, LspError>,
    ) -> Result<Utf16SignatureEffect, FeatureError> {
        let stale_request = || stale(workspace, &self.id, self.version);
        let file = workspace.file(&self.id).ok_or_else(stale_request)?;
        let anchor = file
            .signature_anchors
            .offset(&self.anchor)
            .ok_or_else(stale_request)?;
        if let Some(current) = current {
            current.anchor_in(workspace, file)?;
        }
        let Some(data) = reply()?.filter(|data| !data.help.signatures.is_empty()) else {
            return Ok(if current.is_some() {
                Utf16SignatureEffect::Clear
            } else {
                Utf16SignatureEffect::Keep
            });
        };
        let help = &data.help;
        help.validate_spans()?;
        let active = active_signature_index(help.active_signature, help.signatures.len());
        let same_labels = current.filter(|plan| {
            plan.data
                .help
                .signatures
                .iter()
                .map(|sig| &sig.label)
                .eq(help.signatures.iter().map(|sig| &sig.label))
        });
        let (anchor, active) = if let Some(current) = same_labels {
            let Some(active) = same_label_update(
                active,
                current.active,
                self.context.trigger == Utf16SignatureTrigger::ContentChange,
                |n| current.data.help.parameter_index(n) == help.parameter_index(n),
            ) else {
                return Ok(Utf16SignatureEffect::Keep);
            };
            (current.anchor.clone(), active)
        } else {
            (
                file.signature_anchors
                    .track(anchor, AnchorKind::Tooltip, false),
                active,
            )
        };
        Ok(Utf16SignatureEffect::Show(Utf16SignaturePlan {
            id: self.id,
            version: self.version,
            anchor,
            data: Arc::new(data),
            active,
        }))
    }
}

/// Host action. Keep leaves the entire previous plan unchanged. Clear removes
/// it. Errors are not display actions and need not change the current plan.
#[derive(Debug)]
pub enum Utf16SignatureEffect {
    Keep,
    Clear,
    Show(Utf16SignaturePlan),
}

/// Immutable signature content and a live anchor in the current draft.
#[derive(Clone, Debug)]
pub struct Utf16SignaturePlan {
    id: Utf16DocumentId,
    version: i32,
    anchor: DraftAnchor,
    data: Arc<ReplyData>,
    active: usize,
}

impl Utf16SignaturePlan {
    pub fn uri(&self) -> &str {
        self.id.uri()
    }

    /// The synchronized version from which this response was obtained.
    pub fn version(&self) -> i32 {
        self.version
    }

    /// Anchor in draft UTF-16 units. Accepted edits map it before insertions
    /// at the anchor and to the start of a replacement that covers it.
    pub fn anchor(&self, workspace: &Utf16DocumentWorkspace) -> Result<usize, FeatureError> {
        let file = workspace
            .file(&self.id)
            .ok_or_else(|| stale(workspace, &self.id, self.version))?;
        self.anchor_in(workspace, file)
    }

    fn anchor_in(
        &self,
        workspace: &Utf16DocumentWorkspace,
        file: &Utf16WorkspaceFile,
    ) -> Result<usize, FeatureError> {
        file.signature_anchors
            .offset(&self.anchor)
            .ok_or_else(|| stale(workspace, &self.id, self.version))
    }

    /// Project the stock above-text placement. The host supplies rendering.
    pub fn tooltip(&self, workspace: &Utf16DocumentWorkspace) -> Result<Tooltip, FeatureError> {
        let mut tooltip = Tooltip::new(self.anchor(workspace)?);
        tooltip.above = true;
        Ok(tooltip)
    }

    pub fn signatures(&self) -> &[Utf16SignatureInformation] {
        &self.data.help.signatures
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn signature(&self) -> &Utf16SignatureInformation {
        &self.data.help.signatures[self.active]
    }

    /// An empty raw string omits the block. Structured markup, even empty,
    /// supplies one. Parameter documentation is retained but not displayed.
    pub fn documentation(&self) -> Option<&Utf16SignatureDocumentation> {
        self.signature().documentation.as_ref().filter(
            |doc| !matches!(doc, Utf16SignatureDocumentation::String(text) if text.is_empty()),
        )
    }

    pub fn active_parameter(&self) -> Option<&Utf16SignatureParameter> {
        self.signature()
            .parameters
            .as_ref()?
            .get(self.data.help.parameter_index(self.active)?)
    }

    /// Exact tuple or first matching string span, including surrogate interiors.
    /// An absent or out-of-range parameter index, or a missing string, has no
    /// span. An empty string matches at the start of the signature label.
    pub fn parameter_span(&self) -> Option<Range<usize>> {
        match &self.active_parameter()?.label {
            Utf16SignatureParameterLabel::Offsets(span) => Some(span.clone()),
            Utf16SignatureParameterLabel::String(label) if label.is_empty() => Some(0..0),
            Utf16SignatureParameterLabel::String(label) => self
                .signature()
                .label
                .windows(label.len())
                .position(|part| part == label)
                .map(|start| start..start + label.len()),
        }
    }

    /// Span painted by stock signature help. No span is painted if its end is
    /// zero, even if [`Self::parameter_span`] returned `0..0`.
    pub fn highlight(&self) -> Option<Range<usize>> {
        self.parameter_span().filter(|span| span.end != 0)
    }

    /// Advance without wrapping. Does not change the original server response.
    pub fn next_signature(&self) -> Self {
        Self {
            active: (self.active + 1).min(self.data.help.signatures.len() - 1),
            ..self.clone()
        }
    }

    /// Go back without wrapping. Does not change the original server response.
    pub fn prev_signature(&self) -> Self {
        Self {
            active: self.active.saturating_sub(1),
            ..self.clone()
        }
    }
}

fn stale(workspace: &Utf16DocumentWorkspace, id: &Utf16DocumentId, version: i32) -> FeatureError {
    FeatureError::StaleResponse {
        uri: id.uri().into(),
        requested: version,
        current: workspace.file(id).map(|file| file.version()),
    }
}
