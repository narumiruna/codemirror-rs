use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::{EditError, language::unit_language::viewport::clock::ClockScheduler};

use crate::{
    language::unit_language::viewport::scheduler::{ScheduledViewport, Status},
    utf16::{EditorState, TransactionPlan},
};

use super::{CssUnitIdleStep, CssUnitIdleWork, CssUnitViewport, CssUnitViewportError, attachment};

pub use crate::language::unit_language::viewport::clock::Clock as CssUnitIdleClock;

/// Opt-in host-clock scheduling for the lossless CSS viewport.
///
/// Use one scheduler per view with the CSS viewport attachment. Forward
/// each accepted external update, including focus and geometry reports. Rebuild
/// the scheduler if the host replaces the view state. The host delivers idle
/// wakes and sets their live-round quotas.
///
/// The first eligible wake starts a 30-second window with a 3,000 ms pool.
/// After expiry, only a focused wake renews the pool. A blurred wake can use
/// time that remains. A focused update that changes text or sets a selection
/// adds 50 ms once. Detachment resets the pool.
pub struct CssUnitClockScheduler(pub(in crate::language) ClockScheduler<CssUnitViewport>);

impl CssUnitClockScheduler {
    /// Bind to the accepted view and report initial work without parsing.
    pub fn new(view: &EditorView) -> Result<Self, EditError> {
        ClockScheduler::new(view).map(Self)
    }

    /// Observe an accepted external update. Do not forward this scheduler's
    /// own publication update: it already observes it.
    pub fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }

    /// Return the pending wake ticket. An empty pool can still block delivery.
    pub fn idle_work(&self) -> Option<CssUnitIdleWork> {
        self.0.idle_work()
    }

    /// Consume one wake, with a limit of `rounds` live parser rounds. Stale
    /// tickets and unobserved revisions do not read the clock. A blocked wake
    /// consumes the ticket without parsing.
    ///
    /// A slice stops after an incomplete round if input is pending or elapsed
    /// time exceeds its limit. The limit is the smaller of 100 ms and the
    /// remaining pool. Without an input check, use an additional idle deadline
    /// limit of the greater of 25 ms and the reported time less 5 ms.
    ///
    /// If live work exhausts the pool, stage a cutoff behind the live frontier
    /// only when it increases coverage. Keep the live job for the next wake.
    /// Staging on exhaustion and dispatch do not debit the pool. A strict
    /// staging error does not discard earlier coverage or end the live job.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &CssUnitIdleWork,
        rounds: usize,
        clock: CssUnitIdleClock<'_>,
    ) -> Result<Option<CssUnitIdleStep>, CssUnitViewportError> {
        self.0
            .run_idle(view, work, clock, |slice, viewport, state, target| {
                if let Some(cx) = attachment(state)
                    .map_err(EditError::from)?
                    .as_ref()
                    .and_then(|v| v.timed.as_ref())
                {
                    return cx
                        .idle(target, rounds, slice)
                        .map_err(CssUnitViewportError::Parse);
                }
                viewport
                    .ensure_with(state, target, |job, covered| {
                        let (mut step, used, exhausted) = slice.run(
                            rounds,
                            |quota| job.advance_viewport(target, quota),
                            |step| (step.rounds, step.output.is_some()),
                        )?;
                        step.rounds = used;
                        if exhausted {
                            job.stage_exhausted(&mut step, covered)?;
                        }
                        Ok(step)
                    })
                    .map(|(used, tree)| (used, tree.is_some_and(|tree| tree.covers(target))))
            })
    }
}

impl From<EditError> for CssUnitViewportError {
    fn from(error: EditError) -> Self {
        Self::State(error)
    }
}

impl ScheduledViewport for CssUnitViewport {
    type Error = CssUnitViewportError;

    fn status(&self, state: &EditorState) -> Result<Option<Status>, EditError> {
        Ok(attachment(state)?.and_then(|value| {
            let revision = value.revision.clone()?;
            Some(Status {
                ready: value
                    .timed
                    .as_ref()
                    .and_then(|cx| cx.ready())
                    .map(|s| s.coverage())
                    .or_else(|| self.ready(&revision).map(|s| s.coverage())),
                published: value.syntax.as_ref().map(|s| s.coverage()),
                revision,
            })
        }))
    }

    fn ensure_target(
        &mut self,
        state: &EditorState,
        target: usize,
        rounds: usize,
    ) -> Result<(usize, bool), Self::Error> {
        self.ensure(state, target, rounds)
            .map(|(used, syntax)| (used, syntax.is_some()))
    }

    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        self.publication_plan(state)
    }
}
