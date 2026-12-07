use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::{
    EditError,
    language::unit_language::viewport::clock::{Clock, ClockScheduler},
};

use super::{JsonUnitIdleStep, JsonUnitIdleWork, JsonUnitViewport, JsonUnitViewportError};

/// Signals supplied by the host for one idle wake. All times are in milliseconds.
pub struct JsonUnitIdleClock<'a> {
    /// A nondecreasing clock on the same time base across wakes.
    pub now_ms: &'a mut dyn FnMut() -> u64,
    /// Optional idle time remaining at slice setup. Ignored when the host
    /// supplies an input-pending check, even if no input is pending.
    pub time_remaining_ms: Option<&'a mut dyn FnMut() -> u64>,
    /// Optional input-pending check. Poll after an incomplete live round,
    /// not before the first round. `None` means the signal is unavailable.
    pub input_pending: Option<&'a mut dyn FnMut() -> bool>,
}

/// Host-clock idle policy for the lossless JSON viewport.
///
/// Use one scheduler per view. Forward each accepted external view update once,
/// including focus and geometry reports. Rebuild after whole-view replacement.
/// The host owns wake delivery; there is no timer, thread, or scheduled renewal.
///
/// The first eligible wake opens a 30-second window with a 3000-ms pool, even
/// when blurred. After the window ends, only a focused wake can renew it. An
/// accepted focused document change or explicit selection adds 50 ms once per
/// update, including when the pool is exhausted. Expiry alone does not discard
/// remaining time while blurred. A wake with no remaining time is consumed
/// without running the parser or requesting another wake.
///
/// This shares [`super::JsonUnitScheduler`]'s targets, revision checks, and
/// publication path. A round cap still bounds live work; clock checks cannot
/// interrupt a round or its target staging. This is not browser timing parity.
pub struct JsonUnitClockScheduler(pub(in crate::language) ClockScheduler<JsonUnitViewport>);

impl JsonUnitClockScheduler {
    /// Bind to the accepted state and report initial work if needed. No clock
    /// samples are needed until the host delivers a wake.
    pub fn new(view: &EditorView) -> Result<Self, EditError> {
        ClockScheduler::new(view).map(Self)
    }

    /// Observe an accepted update. Do not forward the scheduler's own
    /// synchronous publication update; it is already observed internally.
    pub fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }

    /// Report the current ticket, if any. A queued ticket can still be blocked
    /// by the pool when delivered. Check again after a wake or view update.
    pub fn idle_work(&self) -> Option<JsonUnitIdleWork> {
        self.0.idle_work()
    }

    /// Deliver one wake. Use at most `rounds` live parser rounds before yielding.
    /// A stale ticket or an unobserved revision does not read the clock.
    ///
    /// The slice is at most the remaining pool and 100 ms. Without an
    /// input-pending check, an idle deadline further limits it to the larger
    /// of 25 ms and its remaining time less 5 ms. Yield on pending input or a
    /// clock sample strictly past the slice end, whichever is checked first.
    ///
    /// The pool is charged for elapsed time through live work and target tree
    /// construction, not for the exhaustion close or dispatch. If exhausted,
    /// the timed worker closes at the observed position if it reaches prior
    /// coverage. It can dispatch the existing tree without increasing coverage.
    /// The round adapter keeps its separate extra closing-round rule.
    /// A slice, input, or round yield with time left does not close a pending
    /// target. Ready publication retries use no live rounds or pool time.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &JsonUnitIdleWork,
        rounds: usize,
        clock: JsonUnitIdleClock<'_>,
    ) -> Result<Option<JsonUnitIdleStep>, JsonUnitViewportError> {
        let clock = Clock {
            now_ms: clock.now_ms,
            time_remaining_ms: clock.time_remaining_ms,
            input_pending: clock.input_pending,
        };
        self.0
            .run_idle(view, work, clock, |slice, viewport, state, target| {
                if let Some(cx) = super::attachment(state)
                    .map_err(EditError::from)?
                    .and_then(|a| a.timed.clone())
                {
                    return cx
                        .idle(target, rounds, slice)
                        .map_err(JsonUnitViewportError::Parse);
                }
                let mut refresh = false;
                let (used, tree) = viewport.ensure_with(state, target, |job, covered| {
                    let (mut step, used, exhausted) = slice.run(
                        rounds,
                        |quota| job.advance_viewport(target, quota),
                        |step| (step.rounds, step.output.is_some()),
                    )?;
                    step.rounds = used;
                    if exhausted {
                        job.stage_exhausted(&mut step, covered)?;
                        refresh = step.output.is_none();
                    }
                    Ok(step)
                })?;
                if refresh && let Some(live) = &viewport.binding {
                    // The pinned worker dispatches setState on pool exhaustion
                    // even when takeTree cannot advance the published tree.
                    live.refresh
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                Ok((used, tree.is_some_and(|tree| tree.covers(target))))
            })
    }
}
