//! Callback registrations for already-routed events in the lossless view.

use std::sync::{Arc, LazyLock};

use codemirror_history::utf16::{redo, undo};

use codemirror_state::utf16::{EditorState, Extension};

pub use super::super::events::{HistoryInput, HostEvent};
use super::{TransactionStep, ViewException, plugins::event_extension};

type Observer =
    Arc<dyn Fn(&EditorState, &HostEvent<'_>) -> Result<(), ViewException> + Send + Sync>;
type Handler =
    Arc<dyn Fn(&EditorState, &mut HostEvent<'_>) -> Result<bool, ViewException> + Send + Sync>;

pub(super) enum EventHook {
    Observe(String, Observer),
    Handle(String, Handler),
    History,
}

/// Observe a named event before any handler, including if the event was
/// already canceled. Observers cannot cancel or accept the event.
pub fn host_event_observer(
    name: impl Into<String>,
    observe: impl Fn(&EditorState, &HostEvent<'_>) -> Result<(), ViewException> + Send + Sync + 'static,
) -> Extension {
    event_extension(EventHook::Observe(name.into(), Arc::new(observe)))
}

/// Handle a named event in extension precedence order. Returning `true`
/// stops dispatch and requests cancellation, even for an uncancelable event.
/// Calling [`HostEvent::prevent_default`] stops dispatch only if the event is
/// canceled. Errors go to the view exception sink.
pub fn host_event_handler(
    name: impl Into<String>,
    handle: impl Fn(&EditorState, &mut HostEvent<'_>) -> Result<bool, ViewException>
    + Send
    + Sync
    + 'static,
) -> Extension {
    event_extension(EventHook::Handle(name.into(), Arc::new(handle)))
}

/// Handle already-routed `beforeinput` events with a [`HistoryInput`] payload.
/// Install a history field separately. The event is canceled even if replay
/// declines, but acceptance requires a replay. Unrelated events pass through.
pub fn history_before_input() -> Extension {
    static HOOK: LazyLock<Extension> = LazyLock::new(|| event_extension(EventHook::History));
    HOOK.clone()
}

pub(super) fn history_step(
    state: &EditorState,
    event: &mut HostEvent<'_>,
) -> Result<Option<TransactionStep>, ViewException> {
    let Some(action) = HistoryInput::from_event(event) else {
        return Ok(None);
    };
    event.prevent_default();
    let prepared = match action {
        HistoryInput::Undo => undo(state),
        HistoryInput::Redo => redo(state),
    };
    prepared
        .and_then(|candidate| candidate.map(TransactionStep::apply).transpose())
        .map_err(|error| ViewException::new(format!("history input: {error:?}")))
}
