//! Routing for already-delivered host events. Callback ordering follows
//! `@codemirror/view` 6.44.0; see `docs/licenses/codemirror-view.txt`.

use std::{any::Any, sync::Arc, time::Duration};

use crate::{EditorState, Extension};

use super::{ViewException, keymap::KeyEvent, log_exception, plugins, tab_focus::FocusKey};

/// An event that the host has routed to the editor. Names are case-sensitive.
/// The native editor does not detect DOM targets, widget ownership, or IME
/// suppression. The host also owns propagation and application of edits.
pub struct HostEvent<'a> {
    name: &'a str,
    data: &'a dyn Any,
    pub(super) focus_key: Option<(FocusKey, Duration)>,
    cancelable: bool,
    prevented: bool,
}

impl<'a> HostEvent<'a> {
    pub fn new(
        name: &'a str,
        data: &'a dyn Any,
        cancelable: bool,
        default_prevented: bool,
    ) -> Self {
        Self {
            name,
            data,
            focus_key: None,
            cancelable,
            prevented: default_prevented,
        }
    }

    /// Build an already-routed key-down event for [`super::EditorView::run_host_event`].
    /// Supply canonical key names and a time from the host's monotonic clock.
    /// The payload stays available to observers and handlers as in [`Self::new`].
    pub fn keydown(
        data: &'a dyn Any,
        key: KeyEvent<'_>,
        time: Duration,
        cancelable: bool,
        default_prevented: bool,
    ) -> Self {
        Self {
            focus_key: Some((key.into(), time)),
            ..Self::new("keydown", data, cancelable, default_prevented)
        }
    }

    pub fn name(&self) -> &'a str {
        self.name
    }

    /// Read a payload provided by the host, if it has the expected type.
    pub fn data<T: Any>(&self) -> Option<&T> {
        self.data.downcast_ref()
    }

    pub fn cancelable(&self) -> bool {
        self.cancelable
    }

    pub fn default_prevented(&self) -> bool {
        self.prevented
    }

    /// Cancel the event if it is cancelable, without changing the handler's
    /// return value. Cancellation and acceptance can be observed separately.
    pub fn prevent_default(&mut self) {
        self.prevented |= self.cancelable;
    }
}

/// A `beforeinput` payload for host undo and redo events.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryInput {
    Undo,
    Redo,
}

impl HistoryInput {
    pub(super) fn from_event(event: &HostEvent<'_>) -> Option<Self> {
        (event.name() == "beforeinput")
            .then(|| event.data::<Self>().copied())
            .flatten()
    }
}

/// Install handling for routed `beforeinput` events with a [`HistoryInput`]
/// payload. The handler cancels the event even when the command has no
/// available history or the state is read-only. It accepts only on replay.
/// This requires [`super::EditorView::run_host_event`], not state-only dispatch.
pub fn history_before_input() -> Extension {
    plugins::event_extension(EventHook::History)
}

type Observer =
    Arc<dyn Fn(&EditorState, &HostEvent<'_>) -> Result<(), ViewException> + Send + Sync>;
type Handler =
    Arc<dyn Fn(&EditorState, &mut HostEvent<'_>) -> Result<bool, ViewException> + Send + Sync>;
pub(super) enum EventHook {
    Observe(String, Observer),
    Handle(String, Handler),
    History,
}

impl EventHook {
    pub(super) fn observe(&self, state: &EditorState, event: &HostEvent<'_>) {
        if let Self::Observe(name, callback) = self
            && name == event.name()
        {
            observer_result(state, callback(state, event));
        }
    }

    pub(super) fn handle(
        &self,
        state: &EditorState,
        event: &mut HostEvent<'_>,
        replay: Option<&mut dyn FnMut(HistoryInput) -> bool>,
    ) -> bool {
        match self {
            Self::Handle(name, callback) if name == event.name() => {
                let result = callback(state, event);
                handler_result(state, event, result)
            }
            Self::History => {
                if let (Some(replay), Some(input)) = (replay, HistoryInput::from_event(event)) {
                    event.prevent_default();
                    replay(input)
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

/// Observe an event before any registered handler, even if it was already
/// canceled after routing. Observers cannot cancel or consume the event.
pub fn host_event_observer(
    name: impl Into<String>,
    observe: impl Fn(&EditorState, &HostEvent<'_>) -> Result<(), ViewException> + Send + Sync + 'static,
) -> Extension {
    plugins::event_extension(EventHook::Observe(name.into(), Arc::new(observe)))
}

/// Handle an event in extension precedence order. Returning `true` stops
/// dispatch and requests cancellation, even when the host event cannot be
/// canceled. Calling [`HostEvent::prevent_default`] stops later handlers only
/// if cancellation changed the flag. Errors go to the view exception sink.
pub fn host_event_handler(
    name: impl Into<String>,
    handle: impl Fn(&EditorState, &mut HostEvent<'_>) -> Result<bool, ViewException>
    + Send
    + Sync
    + 'static,
) -> Extension {
    plugins::event_extension(EventHook::Handle(name.into(), Arc::new(handle)))
}

/// Dispatch a routed event against the current snapshot. Run all matching
/// observers, then matching handlers, then the host default if no handler has
/// accepted or canceled the event. Callbacks must not reenter event dispatch
/// or mutate the host view during this call. The host can queue updates instead.
/// Return `true` if any handler or the default returned `true`; check the event
/// separately for cancellation. This state-only path does not run view plugin
/// instances. Use [`super::EditorView::run_host_event`] when a view is available.
/// Neither path schedules deferred DOM events.
pub fn run_host_event(
    state: &EditorState,
    event: &mut HostEvent<'_>,
    default_handler: impl FnOnce(&mut HostEvent<'_>) -> bool,
) -> bool {
    plugins::run_static_host_event(state, event, default_handler)
}

pub(super) fn observer_result(state: &EditorState, result: Result<(), ViewException>) {
    report_observer_result(result, |error| {
        log_exception(state, error);
    });
}

pub(super) fn handler_result(
    state: &EditorState,
    event: &mut HostEvent<'_>,
    result: Result<bool, ViewException>,
) -> bool {
    apply_handler_result(event, result, |error| {
        log_exception(state, error);
    })
}

pub(super) fn report_observer_result(
    result: Result<(), ViewException>,
    report: impl FnOnce(&ViewException),
) {
    if let Err(error) = result {
        report(&error.with_context("view event observer"));
    }
}

pub(super) fn apply_handler_result(
    event: &mut HostEvent<'_>,
    result: Result<bool, ViewException>,
    report: impl FnOnce(&ViewException),
) -> bool {
    match result {
        Ok(true) => {
            event.prevent_default();
            true
        }
        Ok(false) => false,
        Err(error) => {
            report(&error.with_context("view event handler"));
            false
        }
    }
}

pub(super) fn run_default(
    event: &mut HostEvent<'_>,
    default_handler: impl FnOnce(&mut HostEvent<'_>) -> bool,
) -> bool {
    if !event.default_prevented() && default_handler(event) {
        event.prevent_default();
        true
    } else {
        false
    }
}
