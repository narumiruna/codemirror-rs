use std::sync::Arc;

use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::{
    EditError, Transaction,
    utf16::{EditorState, TransactionPlan},
};

use super::Revision;

const NEAR_END: usize = 1_000;
const PARSE_AHEAD: usize = 100_000;

type Coverage = (usize, bool);

/// One pending idle wake. A later wake, or a wake from another scheduler,
/// cannot use this ticket.
#[derive(Clone, Debug, Eq)]
pub struct IdleWork(Arc<()>);

impl PartialEq for IdleWork {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Work done during one host wake.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IdleStep {
    /// Requested coverage in exact UTF-16 units, capped at EOF.
    pub target: usize,
    /// Parser rounds charged to the wake's live-round quota, excluding staging.
    pub rounds: usize,
    /// Whether the view adopted a new syntax snapshot.
    pub published: bool,
}

/// The scheduler only sees revision identity and coverage. Jobs, parser
/// limits, staging, and effect types belong to the manual workers.
pub(crate) struct Status {
    pub revision: Arc<Revision>,
    pub published: Option<Coverage>,
    pub ready: Option<Coverage>,
}

impl Status {
    fn coverage(&self) -> Option<Coverage> {
        self.published.max(self.ready)
    }
}

fn covers(coverage: Option<Coverage>, upto: usize, len: usize) -> bool {
    coverage.is_some_and(|(end, complete)| upto <= end && (upto < len || complete))
}

pub(crate) trait ScheduledViewport: Default {
    type Error: From<EditError>;

    fn status(&self, state: &EditorState) -> Result<Option<Status>, EditError>;
    fn ensure_target(
        &mut self,
        state: &EditorState,
        target: usize,
        rounds: usize,
    ) -> Result<(usize, bool), Self::Error>;
    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError>;
}

pub(crate) struct Scheduler<V> {
    viewport: V,
    revision: Option<Arc<Revision>>,
    pending: Option<IdleWork>,
}

impl<V: ScheduledViewport> Scheduler<V> {
    pub(crate) fn new(view: &EditorView) -> Result<Self, EditError> {
        let mut scheduler = Self {
            viewport: V::default(),
            revision: None,
            pending: None,
        };
        scheduler.observe(view.state(), view.viewport().interval().end, false)?;
        Ok(scheduler)
    }

    pub(crate) fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.observe(
            update.state(),
            update.viewport().interval().end,
            update.doc_changed() || update.selection_set(),
        )
    }

    pub(crate) fn idle_work(&self) -> Option<IdleWork> {
        self.pending.clone()
    }

    pub(crate) fn is_active(&self) -> bool {
        self.revision.is_some()
    }

    pub(crate) fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &IdleWork,
        rounds: usize,
    ) -> Result<Option<IdleStep>, V::Error> {
        self.run_idle_with(view, work, |viewport, state, target| {
            viewport.ensure_target(state, target, rounds)
        })
    }

    pub(crate) fn run_idle_with(
        &mut self,
        view: &mut EditorView,
        work: &IdleWork,
        ensure_target: impl FnOnce(&mut V, &EditorState, usize) -> Result<(usize, bool), V::Error>,
    ) -> Result<Option<IdleStep>, V::Error> {
        self.run_idle_guarded(
            view,
            work,
            || Some(()),
            |(), viewport, state, target| ensure_target(viewport, state, target),
        )
        .map(|run| run.map(|(step, _)| step))
    }

    pub(crate) fn run_idle_guarded<P>(
        &mut self,
        view: &mut EditorView,
        work: &IdleWork,
        prepare: impl FnOnce() -> Option<P>,
        ensure_target: impl FnOnce(P, &mut V, &EditorState, usize) -> Result<(usize, bool), V::Error>,
    ) -> Result<Option<(IdleStep, Option<ViewUpdate>)>, V::Error> {
        if self.pending.as_ref() != Some(work) {
            return Ok(None);
        }
        let state = view.state();
        let Some(status) = self.viewport.status(state)? else {
            return Ok(None);
        };
        if !self.observed(&status.revision) {
            return Ok(None);
        }
        self.pending = None;
        let Some(policy) = prepare() else {
            return Ok(None);
        };
        let len = state.text().len();
        let end = view.viewport().interval().end;
        let ahead = end.saturating_add(PARSE_AHEAD).min(len);
        let plan = self.viewport.publication_plan(state)?;
        let coverage = status.coverage();
        if plan.is_none() && covers(coverage, ahead, len) {
            return Ok(None);
        }

        let visible_first = coverage.map_or(0, |key| key.0) < end && len - end > NEAR_END;
        let (target, used, done, plan) = if let Some(plan) = plan {
            // Retry a ready publication without replacing it or using live rounds.
            let (target, _) = coverage.expect("ready publication has coverage");
            (target, 0, covers(coverage, ahead, len), Some(plan))
        } else {
            let target = if visible_first { end } else { ahead };
            let (used, done) = ensure_target(policy, &mut self.viewport, state, target)?;
            (target, used, done, self.viewport.publication_plan(state)?)
        };
        let attempted = plan.is_some();
        let (published, accepted) = if let Some(mut plan) = plan {
            // The stock idle worker uses an ordinary, unannotated dispatch.
            plan.annotations
                .retain(|note| note.get(Transaction::add_to_history_annotation()).is_none());
            let update = match view.dispatch(&[plan.as_spec()]) {
                Ok(update) => update,
                Err(error) => {
                    self.request_wake();
                    return Err(error.into());
                }
            };
            let published = self.viewport.status(update.state())?.is_some_and(|next| {
                Arc::ptr_eq(&next.revision, &status.revision) && next.published > status.published
            });
            self.update(&update)?;
            (published, Some(update))
        } else {
            (false, None)
        };
        // An accepted filter can remove the effect. Do not continuously try
        // to adopt that same stage until another view update requests work.
        if (!attempted || published) && (!done || visible_first) {
            self.request_wake();
        }
        Ok(Some((
            IdleStep {
                target,
                rounds: used,
                published,
            },
            accepted,
        )))
    }

    fn observe(&mut self, state: &EditorState, end: usize, input: bool) -> Result<(), EditError> {
        let Some(status) = self.viewport.status(state)? else {
            self.revision = None;
            self.pending = None;
            self.viewport = V::default();
            return Ok(());
        };
        let replaced = !self.observed(&status.revision);
        if (replaced || input || end > status.coverage().map_or(0, |key| key.0))
            && !covers(status.published, state.text().len(), state.text().len())
        {
            self.request_wake();
        }
        if replaced {
            self.revision = Some(status.revision);
        }
        Ok(())
    }

    fn observed(&self, revision: &Arc<Revision>) -> bool {
        self.revision
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, revision))
    }

    fn request_wake(&mut self) {
        self.pending.get_or_insert_with(|| IdleWork(Arc::new(())));
    }
}
