use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::language::unit_language::viewport::scheduler::{ScheduledViewport, Scheduler, Status};

use super::{
    EditError, EditorState, JsonUnitViewport, JsonUnitViewportError, TransactionPlan, attachment,
};

pub use crate::language::unit_language::viewport::scheduler::{
    IdleStep as JsonUnitIdleStep, IdleWork as JsonUnitIdleWork,
};

/// Host-driven idle scheduling for a lossless JSON viewport.
/// Use one scheduler per view, after reporting actual viewport geometry.
/// Forward accepted view updates, including interval-only layout reports.
/// Rebuild the scheduler if the host replaces the whole view state.
/// The host supplies wake delivery and a live-round quota for each wake.
/// Use [`super::JsonUnitClockScheduler`] to also apply a host-clock idle policy.
/// For synchronous prefixes, install
/// [`crate::language_data::JsonLanguage::stock_viewport_extension_utf16`]
/// before creating the view. This scheduler does not parse synchronously,
/// provide browser time budgets, or schedule mounted parsers.
pub struct JsonUnitScheduler(Scheduler<JsonUnitViewport>);

impl JsonUnitScheduler {
    /// Bind to the view's accepted state and request initial work if needed.
    /// This does not parse or publish.
    pub fn new(view: &EditorView) -> Result<Self, EditError> {
        Scheduler::new(view).map(Self)
    }

    /// Observe the result of an accepted transaction or geometry report,
    /// even when only the enclosing viewport interval changed.
    pub fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }

    /// Read the current wake ticket. The host delivers it once.
    pub fn idle_work(&self) -> Option<JsonUnitIdleWork> {
        self.0.idle_work()
    }

    /// Consume a pending wake and use the latest accepted viewport end.
    /// A stale ticket or unobserved revision does no work. Publish a ready
    /// tree through normal view dispatch, including filters and extenders.
    /// Only an adopted tree counts as published. Check [`Self::idle_work`] again
    /// after this call for any follow-up wake.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &JsonUnitIdleWork,
        rounds: usize,
    ) -> Result<Option<JsonUnitIdleStep>, JsonUnitViewportError> {
        self.0.run_idle(view, work, rounds)
    }

    /// Run a wake that ends the host's shared idle budget. Use [`Self::run_idle`]
    /// for a slice limit or input interruption that leaves shared budget.
    /// If live work leaves the target pending, try to publish through the
    /// current frontier when it extends coverage. Closing can use one extra
    /// parser round under the existing parser limits, outside the reported
    /// quota. The tree may extend past that frontier; its coverage does not.
    ///
    /// This is an explicit host signal, not a clock or a conversion of
    /// rounds to time. The host still decides when to deliver another wake.
    pub fn run_idle_to_budget_end(
        &mut self,
        view: &mut EditorView,
        work: &JsonUnitIdleWork,
        rounds: usize,
    ) -> Result<Option<JsonUnitIdleStep>, JsonUnitViewportError> {
        self.0.run_idle_with(view, work, |viewport, state, target| {
            if let Some(cx) = attachment(state)
                .map_err(EditError::from)?
                .and_then(|a| a.timed.clone())
            {
                return cx
                    .exhaust_target(target, rounds)
                    .map_err(JsonUnitViewportError::Parse);
            }
            viewport
                .ensure_slice(state, target, rounds, true)
                .map(|(used, syntax)| (used, syntax.is_some_and(|tree| tree.covers(target))))
        })
    }
}

impl From<EditError> for JsonUnitViewportError {
    fn from(error: EditError) -> Self {
        Self::State(error)
    }
}

impl ScheduledViewport for JsonUnitViewport {
    type Error = JsonUnitViewportError;

    fn status(&self, state: &EditorState) -> Result<Option<Status>, EditError> {
        Ok(attachment(state)?.and_then(|value| {
            let revision = value.revision.clone()?;
            Some(Status {
                ready: self.ready_for(&value, &revision).map(|s| s.coverage()),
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
            .and_then(|a| a.timed.clone())
        {
            return cx
                .ensure_target(target, rounds)
                .map_err(JsonUnitViewportError::Parse);
        }
        self.ensure(state, target, rounds)
            .map(|(used, syntax)| (used, syntax.is_some()))
    }

    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        if let Some(value) = attachment(state)?
            && let (Some(cx), Some(revision)) = (&value.timed, &value.revision)
        {
            return cx.worker_plan(&super::PUBLISH, revision, super::JsonUnitSyntax::coverage);
        }
        let plan = self.publication_plan(state)?;
        if let Some(live) = &self.binding
            && live
                .refresh
                .swap(false, std::sync::atomic::Ordering::Relaxed)
            && plan.is_none()
            && let Some(value) = attachment(state)?
            && value.active.mode.stock()
            && let Some(syntax) = &value.syntax
            && let Some(revision) = &value.revision
            && std::sync::Arc::ptr_eq(revision, &live.revision)
        {
            return super::Publication::plan(
                &super::PUBLISH,
                (revision, syntax),
                (Some(revision), None),
                state.text().len(),
                super::JsonUnitSyntax::coverage,
            );
        }
        Ok(plan)
    }
}
