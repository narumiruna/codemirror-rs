use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::{
    EditError,
    language::unit_language::viewport::{
        clock::ClockScheduler,
        scheduler::{ScheduledViewport, Status},
    },
};

use super::{EditorState, JavaUnitViewport, JavaUnitViewportError, TransactionPlan, attachment};

pub use crate::language::unit_language::viewport::{
    clock::Clock as JavaUnitIdleClock,
    scheduler::{IdleStep as JavaUnitIdleStep, IdleWork as JavaUnitIdleWork},
};

impl From<EditError> for JavaUnitViewportError {
    fn from(error: EditError) -> Self {
        Self::State(error)
    }
}

impl ScheduledViewport for JavaUnitViewport {
    type Error = JavaUnitViewportError;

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
                .map_err(JavaUnitViewportError::Parse);
        }
        self.ensure(state, target, rounds)
            .map(|(used, syntax)| (used, syntax.is_some()))
    }

    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        if let Some(v) = attachment(state)?
            && let (Some(cx), Some(rev)) = (&v.timed, &v.revision)
        {
            return cx.worker_plan(&super::PUBLISH, rev, super::JavaUnitSyntax::coverage);
        }
        self.publication_plan(state)
    }
}

/// Host-clock scheduling for either lossless Java viewport attachment.
/// Use one scheduler per view. Forward each accepted external update,
/// including focus and geometry. Rebuild it if the host replaces the view
/// state. The host delivers idle wakes and sets their live-round quotas.
pub struct JavaUnitClockScheduler(pub(in crate::language) ClockScheduler<JavaUnitViewport>);

impl JavaUnitClockScheduler {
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
    pub fn idle_work(&self) -> Option<JavaUnitIdleWork> {
        self.0.idle_work()
    }

    /// Consume one wake with the host's signals and live-round quota. Stale
    /// tickets do not read the clock. The shared policy uses a 3,000 ms pool
    /// in a 30-second window and at most 100 ms per slice. On pool exhaustion,
    /// stage behind the live frontier if that extends coverage. Publish
    /// through normal view dispatch, including transaction filters.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &JavaUnitIdleWork,
        rounds: usize,
        clock: JavaUnitIdleClock<'_>,
    ) -> Result<Option<JavaUnitIdleStep>, JavaUnitViewportError> {
        self.0
            .run_idle(view, work, clock, |slice, viewport, state, target| {
                if let Some(cx) = attachment(state)
                    .map_err(EditError::from)?
                    .and_then(|v| v.timed.clone())
                {
                    return cx
                        .idle(target, rounds, slice)
                        .map_err(JavaUnitViewportError::Parse);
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
