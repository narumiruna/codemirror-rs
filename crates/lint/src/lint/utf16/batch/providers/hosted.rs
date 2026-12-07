//! The linter scheduler installed in each lossless view. The platform supplies
//! timer wakes and executes futures. Accepted view updates reschedule work.

use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

use codemirror_state::{EditError, utf16::Extension};
use codemirror_view::view::utf16::{
    EditorView, ViewException, ViewPlugin, ViewPluginType, ViewUpdate,
};

use super::{LintBatch, LintFuture, LintSession, Pending};

static PLUGIN: LazyLock<ViewPluginType<(), LintSession>> = LazyLock::new(|| {
    ViewPluginType::define(|ctx, _| LintSession::new(ctx.state, Instant::now()).map_err(exception))
});
static EXTENSION: LazyLock<Extension> = LazyLock::new(|| PLUGIN.of(()));
pub(super) fn extension() -> Extension {
    EXTENSION.clone()
}

fn exception(error: EditError) -> ViewException {
    ViewException::new(format!("lint: {error:?}"))
}

impl ViewPlugin for LintSession {
    fn update(&mut self, update: &ViewUpdate) -> Result<(), ViewException> {
        self.observe_view(update, Instant::now()).map_err(exception)
    }
}

/// Time until the next wake for the installed linter, if pending.
pub fn lint_wait_time(view: &EditorView, now: Instant) -> Option<Duration> {
    view.plugin(&PLUGIN)?.wait_time(now)
}

/// Start only pending work in the installed scheduler. Deliver results with
/// `LintBatch::complete_for` against the live state at completion time.
pub fn force_linting(
    view: &mut EditorView,
) -> Result<Option<(LintBatch, Vec<LintFuture>)>, EditError> {
    poll(view, Instant::now(), true)
}

/// Deliver a platform timer to the installed scheduler. A rescheduled wake
/// can return no work; check `lint_wait_time` again after each delivery.
pub fn poll_linting(
    view: &mut EditorView,
    now: Instant,
) -> Result<Option<(LintBatch, Vec<LintFuture>)>, EditError> {
    poll(view, now, false)
}

fn poll(
    view: &mut EditorView,
    now: Instant,
    force: bool,
) -> Result<Option<(LintBatch, Vec<LintFuture>)>, EditError> {
    Ok(pending(view, now, force)?.map(|run| run.start(view.state(), Some(view))))
}

pub(super) fn pending(
    view: &mut EditorView,
    now: Instant,
    force: bool,
) -> Result<Option<Pending>, EditError> {
    let state = view.state().clone();
    let Some(session) = view.plugin_mut(&PLUGIN) else {
        return Ok(None);
    };
    session.pending(&state, now, force)
}
