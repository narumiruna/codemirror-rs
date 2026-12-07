use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::{
    EditError,
    language::unit_language::viewport::clock::{Clock, ClockScheduler},
};

use super::{LezerUnitIdleStep, LezerUnitIdleWork, LezerUnitViewport, LezerUnitViewportError};

/// Host signals for one wake, in milliseconds.
pub struct LezerUnitIdleClock<'a> {
    /// A nondecreasing clock on the same time base across wakes.
    pub now_ms: &'a mut dyn FnMut() -> u64,
    /// Idle time remaining at slice setup. Ignored if `input_pending` is supplied.
    pub time_remaining_ms: Option<&'a mut dyn FnMut() -> u64>,
    /// Input check after an incomplete live round, not before the first round.
    pub input_pending: Option<&'a mut dyn FnMut() -> bool>,
}

/// Opt-in host-clock policy for the lossless Lezer grammar viewport.
///
/// Use one scheduler per view, with either Lezer grammar viewport attachment.
/// Forward each accepted external update once, including focus and viewport
/// reports. Rebuild after whole-view replacement. The host delivers wake
/// tickets; this policy does not start timers or schedule mounted parsers.
///
/// The first eligible wake starts a 30-second window with 3000 ms to spend.
/// After expiry, only a focused wake can renew it. A blurred wake can still use
/// an unspent balance. Each accepted focused document or explicit selection
/// update adds 50 ms once, even after exhaustion. Detaching resets the window.
/// The targets, revision checks, and dispatch path are the same as for
/// [`super::LezerUnitScheduler`].
pub struct LezerUnitClockScheduler(pub(in crate::language) ClockScheduler<LezerUnitViewport>);

impl LezerUnitClockScheduler {
    /// Bind to the accepted view. Initial work requires a host wake.
    pub fn new(view: &EditorView) -> Result<Self, EditError> {
        ClockScheduler::new(view).map(Self)
    }

    /// Observe an accepted update. Do not forward this scheduler's own
    /// synchronous publication update; it is already observed internally.
    pub fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }

    /// Return the pending ticket. Delivery can still be blocked by an empty pool.
    pub fn idle_work(&self) -> Option<LezerUnitIdleWork> {
        self.0.idle_work()
    }

    /// Deliver one wake with a hard limit of `rounds` live parser rounds.
    /// Stale tickets and unobserved revisions do not sample the clock. A blocked
    /// wake consumes the ticket without parsing or requesting another wake.
    ///
    /// The slice is at most the remaining pool and 100 ms. Without an input
    /// check, a deadline also limits it to `max(25, time_remaining_ms - 5)`.
    /// After each incomplete round, yield for pending input or a clock sample
    /// strictly past the slice end. Clock checks cannot interrupt a round.
    ///
    /// Charge the pool through live work and target tree construction. Only
    /// exhaustion can publish an unfinished target. Close at the current
    /// frontier if it reaches the published coverage, then start a new parse
    /// with the published fragments. A token can extend past that cutoff.
    /// Closure and dispatch are not charged to the pool or live-round quota.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &LezerUnitIdleWork,
        rounds: usize,
        clock: LezerUnitIdleClock<'_>,
    ) -> Result<Option<LezerUnitIdleStep>, LezerUnitViewportError> {
        let clock = Clock {
            now_ms: clock.now_ms,
            time_remaining_ms: clock.time_remaining_ms,
            input_pending: clock.input_pending,
        };
        self.0
            .run_idle(view, work, clock, |slice, viewport, state, target| {
                if let Some(cx) = super::attachment(state)
                    .map_err(EditError::from)?
                    .and_then(|v| v.timed.clone())
                {
                    return cx
                        .idle(target, rounds, slice)
                        .map_err(LezerUnitViewportError::Parse);
                }
                viewport.clocked = true;
                let (used, tree) = viewport.ensure_with(state, target, |job, covered| {
                    let (mut step, used, exhausted) = slice.run(
                        rounds,
                        |quota| job.advance_viewport(target, quota),
                        |step| (step.rounds, step.output.is_some()),
                    )?;
                    step.rounds = used;
                    if exhausted {
                        job.close_clock_slice(&mut step, covered)?;
                    }
                    Ok(step)
                })?;
                Ok((used, tree.is_some_and(|tree| tree.covers(target))))
            })
    }
}
