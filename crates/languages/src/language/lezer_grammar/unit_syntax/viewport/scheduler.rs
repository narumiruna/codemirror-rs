use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::language::unit_language::viewport::scheduler::{ScheduledViewport, Scheduler, Status};

use super::{
    EditError, EditorState, LezerUnitViewport, LezerUnitViewportError, TransactionPlan, attachment,
};

pub use crate::language::unit_language::viewport::scheduler::{
    IdleStep as LezerUnitIdleStep, IdleWork as LezerUnitIdleWork,
};

/// Host-driven idle scheduling for a lossless Lezer grammar viewport.
/// Use one scheduler per view, after reporting actual viewport geometry.
/// Forward accepted view updates (including interval-only layout reports),
/// and rebuild the scheduler if the host replaces the whole view state.
/// The host supplies wake delivery and a live-round quota for each wake.
/// For a host-clock budget, use [`super::LezerUnitClockScheduler`]. Neither
/// scheduler provides browser timing or mounted parser scheduling.
/// For bounded synchronous prefixes, install
/// [`crate::language_data::LezerLanguage::stock_viewport_extension_utf16`].
pub struct LezerUnitScheduler(Scheduler<LezerUnitViewport>);

impl LezerUnitScheduler {
    /// Bind to the view's accepted state and request initial work if needed.
    /// This does not parse or publish.
    pub fn new(view: &EditorView) -> Result<Self, EditError> {
        Scheduler::new(view).map(Self)
    }

    /// Observe the result of an accepted transaction or geometry report.
    /// Use the returned report even when its enclosing interval was the only
    /// change. A rejected transaction must not be reported.
    pub fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }

    /// Return the current wake ticket. Repeated reads return the same ticket
    /// until it is used or canceled. The host delivers it once.
    pub fn idle_work(&self) -> Option<LezerUnitIdleWork> {
        self.0.idle_work()
    }

    /// Consume a pending wake and use the latest accepted viewport end.
    /// Do not run parser work for a stale ticket or an unobserved revision.
    /// If work reaches the target, publish through normal view dispatch,
    /// including filters and extenders. Only an adopted tree counts as published.
    /// After the call the host checks `idle_work` for a follow-up wake.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &LezerUnitIdleWork,
        rounds: usize,
    ) -> Result<Option<LezerUnitIdleStep>, LezerUnitViewportError> {
        self.0.run_idle(view, work, rounds)
    }
}

impl From<EditError> for LezerUnitViewportError {
    fn from(error: EditError) -> Self {
        Self::State(error)
    }
}

impl ScheduledViewport for LezerUnitViewport {
    type Error = LezerUnitViewportError;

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
                .map_err(LezerUnitViewportError::Parse);
        }
        self.ensure(state, target, rounds)
            .map(|(used, syntax)| (used, syntax.is_some()))
    }

    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        if let Some(v) = attachment(state)?
            && let (Some(cx), Some(revision)) = (&v.timed, &v.revision)
        {
            return cx.worker_plan(&super::PUBLISH, revision, super::LezerUnitSyntax::coverage);
        }
        self.publication_plan(state)
    }
}
