//! Per-editor scheduling and state-only worker support for lossless batch lint.

use std::{
    future::{Future, ready},
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};

use codemirror_state::{
    EditError,
    utf16::{ChangeDesc, EditorState, Extension, PhraseMap},
};

use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::lint::{debounce::Debounce, providers::combine_callbacks};

mod hosted;
mod retained;
pub use hosted::{force_linting, lint_wait_time, poll_linting};
pub use retained::{
    LintHost, LintViewDriver, LintViewSnapshot, LocalLintFuture, RetainedLintBatch,
    RetainedLintView,
};

use super::{
    Diagnostic,
    config::{CONFIG, Input},
    extension,
    workers::{LintBatch, LintRun, REVISION},
};

pub type LintResult = Result<Vec<Arc<Diagnostic>>, String>;
pub type LintFuture = Pin<Box<dyn Future<Output = LintResult> + Send>>;
type RunSource = dyn Fn(&EditorState, Option<&EditorView>) -> LintFuture + Send + Sync;

type RunRetained = dyn Fn(RetainedLintView) -> LocalLintFuture + Send + Sync;

#[derive(Clone)]
enum Source {
    Worker(Arc<RunSource>),
    Retained(Arc<RunRetained>),
}

/// A provider called with the accepted state, a borrowed view, or a retained view.
#[derive(Clone)]
pub struct LintSource(Source);

impl LintSource {
    pub fn new(run: impl Fn(&EditorState) -> Vec<Arc<Diagnostic>> + Send + Sync + 'static) -> Self {
        Self::asynchronous(move |state| ready(Ok(run(state))))
    }

    /// Copy or clone anything the future needs from the state before returning it.
    pub fn asynchronous<F>(run: impl Fn(&EditorState) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = LintResult> + Send + 'static,
    {
        Self(Source::Worker(Arc::new(move |state, _| {
            Box::pin(run(state))
        })))
    }

    /// Read the live view, including its current viewport, when the scheduler starts the run.
    pub fn with_view(
        run: impl Fn(&EditorView) -> Vec<Arc<Diagnostic>> + Send + Sync + 'static,
    ) -> Self {
        Self::asynchronous_with_view(move |view| ready(Ok(run(view))))
    }

    /// Capture view data before returning the future. For live access after an await, use
    /// [`Self::with_retained_view`]. Use [`force_linting`] or [`poll_linting`] for borrowed access;
    /// the state-only scheduler reports a source error rather than inventing a viewport.
    pub fn asynchronous_with_view<F>(run: impl Fn(&EditorView) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = LintResult> + Send + 'static,
    {
        Self(Source::Worker(Arc::new(move |_, view| match view {
            Some(view) => Box::pin(run(view)),
            None => Box::pin(ready(Err("lint source requires an EditorView".into()))),
        })))
    }

    /// The callback may keep the handle across awaits and issue synchronous reads,
    /// dispatches and focus requests on the owning UI thread. Start the installed
    /// scheduler through [`LintViewDriver`]. No view borrow crosses an await.
    pub fn with_retained_view<F>(
        run: impl Fn(RetainedLintView) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = LintResult> + 'static,
    {
        Self(Source::Retained(Arc::new(move |view| Box::pin(run(view)))))
    }
}

/// Accepted update data. The installed linter also supplies the complete view update.
/// Supply the composed changes for a group of transactions, and set
/// `selection_set` if any accepted transaction explicitly set a selection.
/// An explicit selection can be unchanged; a mapped selection is not explicit.
pub struct LintUpdate<'a> {
    pub start_state: &'a EditorState,
    pub state: &'a EditorState,
    pub changes: &'a ChangeDesc,
    pub selection_set: bool,
    /// Includes viewport and focus changes. `None` for a state-only update.
    pub view_update: Option<&'a ViewUpdate>,
}

impl LintUpdate<'_> {
    pub fn doc_changed(&self) -> bool {
        !self.changes.is_empty()
    }
}

pub type NeedsRefresh = Arc<dyn Fn(&LintUpdate<'_>) -> bool + Send + Sync>;

/// Scheduling settings shared by all registered providers. The batch marker,
/// tooltip, and auto-panel extensions also contribute to the resolved body lint
/// configuration. Gutter settings are independent.
#[derive(Clone, Default)]
pub struct LintConfig {
    /// Use the longest explicit delay, or 750 ms if none is specified.
    pub delay: Option<Duration>,
    /// Schedule on an accepted update if any predicate returns true. Check
    /// predicates in extension order only when the update does not already
    /// trigger a scan through a document or configuration change.
    pub needs_refresh: Option<NeedsRefresh>,
}

/// Install the per-view scheduler and batch lint state. `None` contributes settings only.
/// Clone the extension to keep its registration identity. Registering the same
/// source in separate extensions creates separate registrations.
pub fn linter(source: Option<LintSource>, config: LintConfig) -> Extension {
    Extension::group([
        extension(),
        hosted::extension(),
        CONFIG.of(Input::Linter(source, config)),
    ])
}

struct Observed {
    revision: Arc<()>,
    inputs: Arc<Vec<Input>>,
    phrases: Vec<Arc<PhraseMap>>,
}

/// Standalone scheduler for state-only use. In an editor use the scheduler
/// installed by [`linter`] instead. For a standalone session, supply accepted updates,
/// wakes the timer, polls provider futures, and applies publication plans from
/// [`LintBatch`]. No timer or executor runs in the background.
#[derive(Default)]
pub struct LintSession {
    observed: Option<Observed>,
    debounce: Debounce,
}

impl LintSession {
    pub fn new(state: &EditorState, now: Instant) -> Result<Self, EditError> {
        let mut session = Self::default();
        session.observe(state, now)?;
        Ok(session)
    }

    /// Track document revisions, resolved body lint configuration, and ordered
    /// phrase map identities. A body settings change schedules a scan. In-flight
    /// results for the current document can still publish. Removing all
    /// [`linter`] registrations cancels scheduling.
    ///
    /// A different list of phrase maps replaces the pending wake instead of
    /// moving its deadline. This does not recreate the view. A change that
    /// restores the same map list before observation does not replace the wake.
    pub fn observe(&mut self, state: &EditorState, now: Instant) -> Result<(), EditError> {
        self.observe_inner(state, now, None)
    }

    /// Observe one accepted host update, instead of observing each intermediate
    /// state separately. Edits that cancel in the composed changes do not alone
    /// schedule a run. The document revision still changes for worker results.
    pub fn observe_update(
        &mut self,
        update: &LintUpdate<'_>,
        now: Instant,
    ) -> Result<(), EditError> {
        self.observe_inner(update.state, now, Some(update))
    }

    fn observe_inner(
        &mut self,
        state: &EditorState,
        now: Instant,
        update: Option<&LintUpdate<'_>>,
    ) -> Result<(), EditError> {
        let inputs = state.facet(&CONFIG)?;
        let configured = || inputs.iter().filter_map(Input::linter);
        let Some(revision) = state
            .field(&REVISION)?
            .filter(|_| configured().next().is_some())
        else {
            *self = Self::default();
            return Ok(());
        };
        let maps = state.config().phrase_maps();
        let phrases_changed = self.observed.as_ref().is_some_and(|old| {
            old.phrases.len() != maps.len()
                || !old.phrases.iter().zip(maps).all(|(a, b)| Arc::ptr_eq(a, b))
        });
        let changed = phrases_changed
            || self.observed.as_ref().is_none_or(|old| {
                let document_changed = update.map_or_else(
                    || !Arc::ptr_eq(&old.revision, &revision),
                    LintUpdate::doc_changed,
                );
                // The resolved facet can be new even after the host switched
                // away from the registrations and then back in one update.
                document_changed || !Arc::ptr_eq(&old.inputs, &inputs)
            });
        if changed
            || update.is_some_and(|update| {
                combine_callbacks(
                    configured().filter_map(|(_, config)| config.needs_refresh.as_ref()),
                )
                .any(|refresh| refresh(update))
            })
        {
            self.debounce.schedule(
                now,
                configured().filter_map(|(_, config)| config.delay),
                phrases_changed,
            );
        }
        let phrases = match self.observed.take() {
            Some(old) if !phrases_changed => old.phrases,
            _ => state.config().phrase_maps().cloned().collect(),
        };
        self.observed = Some(Observed {
            revision,
            inputs,
            phrases,
        });
        Ok(())
    }

    /// Observe a batch published by the lossless view, with its composed edit
    /// and accepted selection metadata.
    pub fn observe_view(&mut self, update: &ViewUpdate, now: Instant) -> Result<(), EditError> {
        self.observe_update(
            &LintUpdate {
                start_state: update.start_state(),
                state: update.state(),
                changes: update.changes().desc(),
                selection_set: update.selection_set(),
                view_update: Some(update),
            },
            now,
        )
    }

    /// Time until the next scheduler wake, if any. This is not necessarily the
    /// time until a run: a later update can move the deadline past that wake.
    pub fn wait_time(&self, now: Instant) -> Option<Duration> {
        self.debounce.wait_time(now)
    }

    /// Observe the state and handle a scheduled wake. Providers start in
    /// extension precedence order. Report each result to the returned batch
    /// with its index in the future list and the time when it completed.
    pub fn take_due(
        &mut self,
        state: &EditorState,
        now: Instant,
    ) -> Result<Option<(LintBatch, Vec<LintFuture>)>, EditError> {
        Ok(self
            .pending(state, now, false)?
            .map(|run| run.start(state, None)))
    }

    /// Observe the state and start only pending work, without waiting for the
    /// next wake. A second force with no further change does not run providers.
    pub fn force(
        &mut self,
        state: &EditorState,
        now: Instant,
    ) -> Result<Option<(LintBatch, Vec<LintFuture>)>, EditError> {
        Ok(self
            .pending(state, now, true)?
            .map(|run| run.start(state, None)))
    }

    fn pending(
        &mut self,
        state: &EditorState,
        now: Instant,
        force: bool,
    ) -> Result<Option<Pending>, EditError> {
        self.observe(state, now)?;
        let pending = if force {
            self.debounce.force()
        } else {
            self.debounce.take_due(now)
        };
        if pending.is_none() {
            return Ok(None);
        }
        let (Some(observed), Some(run)) = (&self.observed, LintRun::start(state)?) else {
            return Ok(None);
        };
        let sources: Vec<_> = observed
            .inputs
            .iter()
            .filter_map(Input::linter)
            .filter_map(|(source, _)| source.clone())
            .collect();
        Ok((!sources.is_empty()).then_some(Pending { run, sources }))
    }
}

struct Pending {
    run: LintRun,
    sources: Vec<LintSource>,
}

impl Pending {
    fn start(self, state: &EditorState, view: Option<&EditorView>) -> (LintBatch, Vec<LintFuture>) {
        let batch = LintBatch::new(self.run, self.sources.len());
        let futures = self
            .sources
            .into_iter()
            .map(|source| match source.0 {
                Source::Worker(run) => run(state, view),
                Source::Retained(_) => {
                    Box::pin(ready(Err("lint source requires a LintViewDriver".into())))
                }
            })
            .collect();
        (batch, futures)
    }
}
