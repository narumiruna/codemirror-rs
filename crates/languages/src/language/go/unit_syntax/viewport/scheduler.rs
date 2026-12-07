use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::language::unit_language::viewport::scheduler::{ScheduledViewport, Scheduler, Status};

use super::{
    EditError, EditorState, GoUnitViewport, GoUnitViewportError, TransactionPlan, attachment,
};

pub use crate::language::unit_language::viewport::scheduler::{
    IdleStep as GoUnitIdleStep, IdleWork as GoUnitIdleWork,
};

/// Host-driven idle scheduling for a lossless Go viewport. Use one scheduler
/// per view. Report actual geometry and forward accepted view updates, even
/// interval-only reports. Rebuild the scheduler if the host replaces the view
/// state. The host delivers wakes and sets their live-round quotas.
pub struct GoUnitScheduler(Scheduler<GoUnitViewport>);

impl GoUnitScheduler {
    /// Bind to the current view and request work if needed, without parsing.
    pub fn new(view: &EditorView) -> Result<Self, EditError> {
        Scheduler::new(view).map(Self)
    }

    /// Observe an accepted transaction or geometry report.
    pub fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }

    /// Return the pending wake ticket, if any. The host delivers it once.
    pub fn idle_work(&self) -> Option<GoUnitIdleWork> {
        self.0.idle_work()
    }

    /// Consume a wake for the latest observed revision, using current view
    /// geometry. Publish through normal view dispatch, including filters.
    /// Check [`Self::idle_work`] again for any follow-up wake.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &GoUnitIdleWork,
        rounds: usize,
    ) -> Result<Option<GoUnitIdleStep>, GoUnitViewportError> {
        self.0.run_idle(view, work, rounds)
    }
}

impl From<EditError> for GoUnitViewportError {
    fn from(error: EditError) -> Self {
        Self::State(error)
    }
}

impl ScheduledViewport for GoUnitViewport {
    type Error = GoUnitViewportError;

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
                .map_err(GoUnitViewportError::Parse);
        }
        self.ensure(state, target, rounds)
            .map(|(used, syntax)| (used, syntax.is_some()))
    }

    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        if let Some(v) = attachment(state)?
            && let (Some(cx), Some(revision)) = (&v.timed, &v.revision)
        {
            return cx.worker_plan(&super::PUBLISH, revision, super::GoUnitSyntax::coverage);
        }
        self.publication_plan(state)
    }
}
