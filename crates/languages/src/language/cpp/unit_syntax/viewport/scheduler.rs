use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::language::unit_language::viewport::scheduler::{ScheduledViewport, Scheduler, Status};

use super::{
    CppUnitViewport, CppUnitViewportError, EditError, EditorState, TransactionPlan, attachment,
};

pub use crate::language::unit_language::viewport::scheduler::{
    IdleStep as CppUnitIdleStep, IdleWork as CppUnitIdleWork,
};

/// Host-driven idle scheduling for a lossless C or C++ viewport. Use one scheduler
/// per view. Report actual geometry and forward accepted view updates, even
/// interval-only reports. Rebuild the scheduler if the host replaces the view
/// state. The host delivers wakes and sets their live-round quotas.
pub struct CppUnitScheduler(Scheduler<CppUnitViewport>);

impl CppUnitScheduler {
    /// Bind to the current view and request work if needed, without parsing.
    pub fn new(view: &EditorView) -> Result<Self, EditError> {
        Scheduler::new(view).map(Self)
    }

    /// Observe an accepted transaction or geometry report.
    pub fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }

    /// Return the pending wake ticket, if any. The host delivers it once.
    pub fn idle_work(&self) -> Option<CppUnitIdleWork> {
        self.0.idle_work()
    }

    /// Consume a wake for the latest observed revision. Use the current
    /// viewport interval, not the individual visible ranges. Work targets the
    /// uncovered viewport first if it ends more than 1,000 units before EOF.
    /// Otherwise it targets 100,000 units past the viewport end, capped at EOF.
    /// Publish through normal view dispatch, including filters. Check
    /// [`Self::idle_work`] again for a follow-up wake.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &CppUnitIdleWork,
        rounds: usize,
    ) -> Result<Option<CppUnitIdleStep>, CppUnitViewportError> {
        self.0.run_idle(view, work, rounds)
    }
}

impl From<EditError> for CppUnitViewportError {
    fn from(error: EditError) -> Self {
        Self::State(error)
    }
}

impl ScheduledViewport for CppUnitViewport {
    type Error = CppUnitViewportError;

    fn status(&self, state: &EditorState) -> Result<Option<Status>, EditError> {
        Ok(attachment(state)?.and_then(|value| {
            let revision = value.revision.clone()?;
            Some(Status {
                ready: self.ready(&revision).map(|s| s.coverage()),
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
