use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::{
    EditError,
    language::unit_language::viewport::{
        clock::ClockScheduler,
        scheduler::{ScheduledViewport, Status},
    },
};

use super::{EditorState, TransactionPlan, WastUnitViewport, WastUnitViewportError, attachment};

pub use crate::language::unit_language::viewport::{
    clock::Clock as WastUnitIdleClock,
    scheduler::{IdleStep as WastUnitIdleStep, IdleWork as WastUnitIdleWork},
};

impl From<EditError> for WastUnitViewportError {
    fn from(error: EditError) -> Self {
        Self::State(error)
    }
}

impl ScheduledViewport for WastUnitViewport {
    type Error = WastUnitViewportError;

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
        if let Some(cx) = attachment(state)
            .map_err(EditError::from)?
            .and_then(|v| v.timed.clone())
        {
            return cx
                .ensure_target(target, rounds)
                .map_err(WastUnitViewportError::Parse);
        }
        self.ensure(state, target, rounds)
            .map(|(used, syntax)| (used, syntax.is_some()))
    }

    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        if let Some(value) = attachment(state)?
            && let (Some(cx), Some(revision)) = (&value.timed, &value.revision)
        {
            return cx.worker_plan(&super::PUBLISH, revision, super::WastUnitSyntax::coverage);
        }
        self.publication_plan(state)
    }
}

/// Host-clock scheduling for either lossless WAST viewport attachment.
/// Use one scheduler per view. Forward accepted external updates, including
/// focus and geometry, and rebuild it if the host replaces the view state.
/// The host delivers idle wakes and sets their live-round quotas.
pub struct WastUnitClockScheduler(pub(in crate::language) ClockScheduler<WastUnitViewport>);

impl WastUnitClockScheduler {
    /// Bind to the view and report initial work without parsing.
    pub fn new(view: &EditorView) -> Result<Self, EditError> {
        ClockScheduler::new(view).map(Self)
    }

    /// Observe an accepted external update. Do not forward the scheduler's
    /// own publication update: the scheduler already observes it.
    pub fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }

    /// Return the pending wake ticket, if any.
    pub fn idle_work(&self) -> Option<WastUnitIdleWork> {
        self.0.idle_work()
    }

    /// Consume one wake with the host's signals and live-round quota. Stale
    /// tickets do not read the clock. The shared policy uses a 3,000 ms pool
    /// in a 30-second window and at most 100 ms per slice. On pool exhaustion,
    /// a timed attachment closes at the parsed position if it reaches previous
    /// coverage. The next job starts from fragments. If still behind coverage,
    /// dispatch the existing tree. The deterministic adapter instead stages
    /// behind the live frontier. Publications pass through transaction filters.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &WastUnitIdleWork,
        rounds: usize,
        clock: WastUnitIdleClock<'_>,
    ) -> Result<Option<WastUnitIdleStep>, WastUnitViewportError> {
        self.0
            .run_idle(view, work, clock, |slice, viewport, state, target| {
                if let Some(cx) = super::attachment(state)
                    .map_err(EditError::from)?
                    .and_then(|v| v.timed.clone())
                {
                    return cx
                        .idle(target, rounds, slice)
                        .map_err(WastUnitViewportError::Parse);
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
