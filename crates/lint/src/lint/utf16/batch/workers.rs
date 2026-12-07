//! Checked worker publication and result batching for lossless diagnostics.

use std::{
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{
        EditorState, StateEffect, StateEffectType, StateField, StateFieldOptions, StateUpdate,
        Text, TransactionPlan,
    },
};

use crate::lint::batch_results::BatchResults;

use super::{Diagnostic, plan, set_diagnostics};

pub(super) static REVISION: LazyLock<StateField<()>> = LazyLock::new(|| {
    StateField::define_shared(
        |_| Ok(Arc::new(())),
        |old, update| {
            Ok(if update.changes().is_empty() {
                old.clone()
            } else {
                Arc::new(())
            })
        },
        StateFieldOptions::default(),
    )
});

struct Publication {
    revision: Arc<()>,
    diagnostics: Vec<Arc<Diagnostic>>,
}

static PUBLISH: LazyLock<StateEffectType<Publication>> = LazyLock::new(StateEffectType::new);

pub(super) fn current_publication<'a>(
    effect: &'a StateEffect,
    update: &StateUpdate<'_>,
) -> Result<Option<&'a [Arc<Diagnostic>]>, ConfigurationError> {
    let Some(publication) = effect.get(&PUBLISH).filter(|_| update.changes().is_empty()) else {
        return Ok(None);
    };
    let revision = update.start().field(&REVISION)?;
    Ok(revision
        .filter(|revision| Arc::ptr_eq(revision, &publication.revision))
        .map(|_| publication.diagnostics.as_slice()))
}

/// A captured document for a diagnostic worker. A capture retains the exact
/// units and stored line breaks, not the editor state or configuration.
#[derive(Clone, Debug)]
pub struct LintRun {
    text: Text,
    revision: Arc<()>,
    plan: TransactionPlan,
}

impl LintRun {
    /// Return `None` if batch lint is inactive.
    pub fn start(state: &EditorState) -> Result<Option<Self>, EditError> {
        let Some(revision) = state.field(&REVISION)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            text: state.text().clone(),
            revision,
            plan: plan(state)?,
        }))
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Build the pinned `setDiagnostics` transaction for immediate dispatch.
    /// Compare document identity, not text equality or lint field identity.
    /// A source can finish after its extension was removed; on the same
    /// document its result installs lint again. Observers see the ordinary
    /// public diagnostics effect. Do not queue this plan for a later state.
    pub fn finish_for(
        &self,
        state: &EditorState,
        diagnostics: Vec<Arc<Diagnostic>>,
    ) -> Result<Option<TransactionPlan>, EditError> {
        if !self.text.same_node(state.text()) {
            return Ok(None);
        }
        set_diagnostics(state, diagnostics).map(Some)
    }

    /// Publish ranges in the captured coordinates. An empty list clears the
    /// batch. Selection changes do not make the result stale. The field checks
    /// the revision again when this is applied, including for a clear.
    /// A document edit in the same plan suppresses publication. The plan is
    /// bound to the captured length, like other unit plans.
    pub fn finish(&self, diagnostics: Vec<Arc<Diagnostic>>) -> TransactionPlan {
        let mut plan = self.plan.clone();
        plan.effects.push(PUBLISH.of(Publication {
            revision: self.revision.clone(),
            diagnostics,
        }));
        plan
    }
}

/// Timing and result collection for a set of worker operations on one lint run.
/// The caller starts the operations and reports their completion in event order.
/// This type does not run sources or create a timer.
pub struct LintBatch {
    run: LintRun,
    results: BatchResults<Diagnostic>,
}

impl LintBatch {
    pub fn new(run: LintRun, source_count: usize) -> Self {
        Self {
            run,
            results: BatchResults::new(source_count),
        }
    }

    /// Accept one completion for this index. Return errors to the caller. Each
    /// successful result can reset a 200 ms gap for partial publication; when
    /// all providers succeed, publish immediately. Results retain identity and
    /// are concatenated in completion order, including after partial publication.
    pub fn complete(
        &mut self,
        index: usize,
        result: Result<Vec<Arc<Diagnostic>>, String>,
        now: Instant,
    ) -> Result<Option<TransactionPlan>, String> {
        Ok(self
            .results
            .complete(index, result, now)?
            .map(|list| self.run.finish(list)))
    }

    /// Report a result at the point of dispatch. Unlike [`Self::complete`],
    /// this emits `SET_DIAGNOSTICS_EFFECT` and skips stale work before any
    /// transaction is sent. Apply only to the supplied state. Partial wakes
    /// use [`Self::take_due_for`] with the then-current state.
    pub fn complete_for(
        &mut self,
        state: &EditorState,
        index: usize,
        result: Result<Vec<Arc<Diagnostic>>, String>,
        now: Instant,
    ) -> Result<Option<TransactionPlan>, String> {
        match self.results.complete(index, result, now)? {
            Some(rows) => self
                .run
                .finish_for(state, rows)
                .map_err(|err| format!("{err:?}")),
            None => Ok(None),
        }
    }

    /// Publish a due partial batch against the live document, just as for
    /// [`Self::complete_for`]. No plan is sent for a stale document.
    pub fn take_due_for(
        &mut self,
        state: &EditorState,
        now: Instant,
    ) -> Result<Option<TransactionPlan>, EditError> {
        match self.results.take_due(now) {
            Some(rows) => self.run.finish_for(state, rows),
            None => Ok(None),
        }
    }

    pub fn wait_time(&self, now: Instant) -> Option<Duration> {
        self.results.wait_time(now)
    }

    /// On a due wake, publish the complete list collected so far.
    pub fn take_due(&mut self, now: Instant) -> Option<TransactionPlan> {
        Some(self.run.finish(self.results.take_due(now)?))
    }
}
