use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::language::unit_language::viewport::scheduler::{ScheduledViewport, Scheduler, Status};

use super::{
    EditError, EditorState, TransactionPlan, XmlUnitViewport, XmlUnitViewportError, attachment,
};

pub use crate::language::unit_language::viewport::scheduler::{
    IdleStep as XmlUnitIdleStep, IdleWork as XmlUnitIdleWork,
};

/// Host-driven idle scheduling for a lossless XML viewport. Use one scheduler
/// per view. Report actual geometry and forward accepted view updates, even
/// interval-only reports. Rebuild the scheduler if the host replaces the
/// view state. The host delivers wakes and sets their live-round quotas.
/// Use [`super::XmlUnitClockScheduler`] to apply the host-clock idle policy.
pub struct XmlUnitScheduler(Scheduler<XmlUnitViewport>);

impl XmlUnitScheduler {
    /// Bind to the current view and request work if needed, without parsing.
    pub fn new(view: &EditorView) -> Result<Self, EditError> {
        Scheduler::new(view).map(Self)
    }

    /// Observe an accepted transaction or geometry report.
    pub fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }

    /// Return the pending wake ticket, if any. The host delivers it once.
    pub fn idle_work(&self) -> Option<XmlUnitIdleWork> {
        self.0.idle_work()
    }

    /// Consume a wake for the latest observed revision, using current view
    /// geometry. Publish through normal view dispatch, including filters.
    /// Check [`Self::idle_work`] again for any follow-up wake.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &XmlUnitIdleWork,
        rounds: usize,
    ) -> Result<Option<XmlUnitIdleStep>, XmlUnitViewportError> {
        self.0.run_idle(view, work, rounds)
    }
}

impl From<EditError> for XmlUnitViewportError {
    fn from(error: EditError) -> Self {
        Self::State(error)
    }
}

impl ScheduledViewport for XmlUnitViewport {
    type Error = XmlUnitViewportError;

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
                .map_err(XmlUnitViewportError::Parse);
        }
        self.ensure(state, target, rounds)
            .map(|(used, syntax)| (used, syntax.is_some()))
    }

    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        if let Some(value) = attachment(state)?
            && let (Some(cx), Some(revision)) = (&value.timed, &value.revision)
        {
            return cx.worker_plan(&super::PUBLISH, revision, super::XmlUnitSyntax::coverage);
        }
        self.publication_plan(state)
    }
}
