use std::sync::{Arc, LazyLock};

use codemirror_state::utf16::{EditorState, Extension, Facet};

use super::{ViewException, ViewUpdate};

type Listener = Arc<dyn Fn(&ViewUpdate) -> Result<(), ViewException> + Send + Sync>;
type Sink = Arc<dyn Fn(&ViewException) + Send + Sync>;

static UPDATE_LISTENERS: LazyLock<Facet<Listener, Vec<Listener>>> = LazyLock::new(Facet::collect);
static EXCEPTION_SINKS: LazyLock<Facet<Sink, Vec<Sink>>> = LazyLock::new(Facet::collect);

/// Register a listener for accepted view updates. Listeners run in extension
/// order from the resulting state. Resets do not call listeners. An error
/// does not undo the update or remove the listener.
pub fn update_listener(
    listener: impl Fn(&ViewUpdate) -> Result<(), ViewException> + Send + Sync + 'static,
) -> Extension {
    UPDATE_LISTENERS.of(Arc::new(listener))
}

/// Register a callback error sink. Only the first sink receives reports.
pub fn exception_sink(sink: impl Fn(&ViewException) + Send + Sync + 'static) -> Extension {
    EXCEPTION_SINKS.of(Arc::new(sink))
}

/// Report a callback failure. Return false without a configured sink.
pub fn log_exception(state: &EditorState, error: &ViewException) -> bool {
    let Ok(sinks) = state.facet(&EXCEPTION_SINKS) else {
        return false;
    };
    let Some(sink) = sinks.first() else {
        return false;
    };
    sink(error);
    true
}

pub(super) fn run_listeners<E>(
    update: &ViewUpdate,
    mut on_error: impl FnMut(ViewException) -> Result<(), E>,
) -> Result<(), E> {
    if update.view_reset() || update.is_empty() {
        return Ok(());
    }
    for listener in update
        .state()
        .facet(&UPDATE_LISTENERS)
        .expect("typed update listener facet")
        .iter()
    {
        if let Err(error) = listener(update) {
            on_error(error)?;
        }
    }
    Ok(())
}

pub(super) fn notify(update: &ViewUpdate, current_state: impl Fn() -> EditorState) {
    let Ok(()) = run_listeners(update, |error| {
        log_exception(
            &current_state(),
            &error.with_context("view update listener"),
        );
        Ok::<_, std::convert::Infallible>(())
    });
}
