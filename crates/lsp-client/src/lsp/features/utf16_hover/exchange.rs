use codemirror_state::{
    EditError,
    utf16::{EditorState, PreparedTransaction, SnapshotIdentity, StateEffect, TransactionSpec},
};
use codemirror_view::view::utf16::tooltips::{HoverRequest, HoverSession, HoverTooltip, Tooltip};

use super::{
    FeatureError, LspError, Utf16DocumentId, Utf16DocumentWorkspace, Utf16Hover, Utf16HoverRequest,
    hover_request_utf16,
};

/// One deferred View call and its matching prepared LSP request. The host
/// must match the RPC ID, forward accepted view updates, and drive retries.
#[derive(Debug)]
pub struct Utf16HoverExchange {
    call: HoverRequest,
    request: Utf16HoverRequest,
}

/// Bind a routed View call from [`super::hover_tooltips_utf16`] to the current
/// synchronized LSP draft. The host must check the capability and send sync
/// notifications before sending this request. Decline a foreign call, a
/// removed source, or a view with different text. An unsynced draft still
/// returns an error and leaves the call available for preparation after sync.
pub fn hover_exchange_utf16(
    workspace: &Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    state: &EditorState,
    session: &mut HoverSession,
    source: &HoverTooltip,
    call: HoverRequest,
) -> Result<Option<Utf16HoverExchange>, FeatureError> {
    if source.id() != call.source || source.active(state).is_none() {
        return Ok(None);
    }
    let file = workspace
        .file(id)
        .ok_or_else(|| LspError::MissingDocument(id.uri().into()))?;
    if file.draft() != state.text() {
        return Ok(None);
    }
    let Some(request) = hover_request_utf16(workspace, id, call.target.pos)? else {
        return Ok(None);
    };
    Ok(session
        .defer(call)
        .then_some(Utf16HoverExchange { call, request }))
}

impl Utf16HoverExchange {
    pub fn request(&self) -> &Utf16HoverRequest {
        &self.request
    }

    /// Consume a matching RPC reply. Ignore a stale View call before decoding
    /// JSON. An empty reply consumes the call but does not show a tooltip.
    /// Errors do not publish; View can retry on a later accepted update.
    pub fn resolve_from_json(
        self,
        workspace: &Utf16DocumentWorkspace,
        state: &EditorState,
        session: &mut HoverSession,
        reply: &str,
    ) -> Result<Option<Utf16HoverPublication>, FeatureError> {
        if !session.is_deferred(state, self.call)
            || workspace
                .file(&self.request.id)
                .is_none_or(|file| file.draft() != state.text())
        {
            return Ok(None);
        }
        let Some(hover) = self.request.resolve_from_json(workspace, reply)? else {
            session.complete(state, self.call, Vec::new());
            return Ok(None);
        };
        let tooltip = hover.tooltip();
        Ok(session
            .complete(state, self.call, vec![tooltip.clone()])
            .map(|effect| Utf16HoverPublication {
                snapshot: state.snapshot_identity(),
                effect,
                tooltip,
                hover,
            }))
    }
}

/// A publication and inert display data. Keep the data by `tooltip.id()`
/// only if the accepted update publishes that section. The host renders the
/// data and removes it when the section is dismissed.
pub struct Utf16HoverPublication {
    snapshot: SnapshotIdentity,
    effect: StateEffect,
    pub tooltip: Tooltip,
    pub hover: Utf16Hover,
}

impl Utf16HoverPublication {
    /// Prepare the publication on its original state so normal transaction
    /// hooks can accept or filter it. Return no transaction on a newer state.
    pub fn prepare<'a>(
        &self,
        state: &'a EditorState,
    ) -> Result<Option<PreparedTransaction<'a>>, EditError> {
        if !self.snapshot.matches(state) {
            return Ok(None);
        }
        state
            .prepare_transaction(&[TransactionSpec {
                effects: std::slice::from_ref(&self.effect),
                ..TransactionSpec::default()
            }])
            .map(Some)
    }
}
