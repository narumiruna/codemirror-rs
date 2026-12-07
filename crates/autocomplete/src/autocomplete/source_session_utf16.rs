use std::{
    cmp::Ordering,
    collections::VecDeque,
    ops::Range,
    sync::{Arc, LazyLock},
    time::Duration,
};

use codemirror_state::{
    Annotation, Assoc, ConfigurationError, EditError, MapMode, RangeTouch,
    utf16::{
        ChangeDesc, EditorState, Extension, Facet, PreparedTransaction, StateEffect,
        StateEffectType,
    },
};
use codemirror_view::view::utf16::TransactionStep;

use super::{
    MatchMode,
    apply_utf16::{PickedCompletion, picked_completion},
    ranking::utf16::Completion,
    session::{CompletionStatus, CompletionStep, publication::PublicationTimers},
    session_utf16::{CompletionAction, CompletionRow, CompletionSession, prepare_action, project},
    source_utf16::{
        CompletionRequest, CompletionResultWithHooks, CompletionSource, CompletionSourceResult,
        CompletionSourceWithHooks, CompletionUpdateContext, DeferredCompletionSource,
    },
};

pub(super) mod selectors;

struct SourceStep<'a> {
    previous_pos: usize,
    changes: &'a ChangeDesc,
    selection_set: bool,
    effects: &'a [StateEffect],
}

/// Activation and ranking settings for the UTF-16 source driver.
#[derive(Clone, Copy, Debug)]
pub struct CompletionSourceConfig {
    pub activate_on_typing: bool,
    pub typing_delay: Duration,
    pub select_on_open: bool,
    pub match_mode: MatchMode,
}

impl Default for CompletionSourceConfig {
    fn default() -> Self {
        Self {
            activate_on_typing: true,
            typing_delay: Duration::from_millis(100),
            select_on_open: true,
            match_mode: MatchMode::Fuzzy,
        }
    }
}

static SELECT: LazyLock<StateEffectType<Option<usize>>> = LazyLock::new(StateEffectType::new);

/// Select one row in the list, or clear the selection with `None`. Forward
/// the accepted effect to the source session. It changes no document text
/// and has no effect without an open list or for an out-of-range index.
pub fn set_selected_completion(index: Option<usize>) -> StateEffect {
    SELECT.of(index)
}

type Activate = Arc<dyn Fn(&PickedCompletion) -> bool + Send + Sync>;
static ACTIVATE: LazyLock<Facet<Activate, Vec<Activate>>> = LazyLock::new(Facet::collect);

/// Install a predicate for reopening completion after a pick. The session
/// reads it from the accepted state, once per provider on an annotated
/// `input.complete` step and again when the query worker observes the step.
/// A true result for a provider discards its old result and queues
/// an implicit query even when typing activation is disabled.
///
/// Clones of the same extension are equivalent. A session rejects distinct
/// predicates installed at the same time.
pub fn activate_on_completion(
    predicate: impl Fn(&PickedCompletion) -> bool + Send + Sync + 'static,
) -> Extension {
    ACTIVATE.of(Arc::new(predicate))
}

fn activation(state: &EditorState) -> Result<Option<Activate>, EditError> {
    let inputs = state.facet(&ACTIVATE)?;
    let Some(first) = inputs.first() else {
        return Ok(None);
    };
    if inputs.iter().any(|input| !Arc::ptr_eq(first, input)) {
        return Err(ConfigurationError::InvalidFieldData.into());
    }
    Ok(Some(first.clone()))
}

type Compare = dyn Fn(&Completion<'_>, &Completion<'_>) -> Ordering + Send + Sync;
type Clock = dyn Fn() -> Duration + Send + Sync;

struct DeferredSync {
    interval: Duration,
    clock: Box<Clock>,
    timers: PublicationTimers<Timer>,
}

// If deadlines tie, run the timer that was armed first.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct Timer {
    due: Duration,
    order: u64,
}

impl Timer {
    fn arm(due: Duration, next: &mut u64) -> Self {
        let order = *next;
        *next = next.wrapping_add(1);
        Self { due, order }
    }
}

#[derive(Default, PartialEq, Eq)]
enum Composition {
    #[default]
    None,
    Started,
    Typed,
    MovedAfterTyping,
}

/// Drives registered UTF-16 sources at the main caret. Forward each accepted
/// [`TransactionStep`] in order, and call [`Self::poll`] at the reported deadline
/// on the same monotonic clock. Call [`Self::resolve`] on the session owner when
/// a deferred provider replies. The session does not run workers or timers.
/// By default, synchronous batches and deferred replies publish independently.
/// Use [`Self::new_with_deferred_sync`] to share a publication deadline across
/// synchronous and deferred sources. Removing a registration does not cancel
/// its in-flight request. The request can still supply a result if the same
/// callback returns before the reply is processed. Otherwise it cannot add
/// rows. A reset or other normal cancellation rule still applies while the
/// source is absent.
/// The host owns dispatch, keys, rendering, and any timeout for a slow provider.
/// Make a new session when replacing the view state without a transaction.
pub struct CompletionSourceSession {
    state: EditorState,
    base_config: CompletionSourceConfig,
    config: CompletionSourceConfig,
    compare: Box<Compare>,
    sources: Vec<Source>,
    detached: Vec<Detached>,
    // Parallel to the ranked rows, including while a publication is retained.
    displayed_sources: Vec<Callback>,
    // The shared start delay is separate from the explicit flag of each source.
    start_queued: bool,
    query_timer: Option<Timer>,
    deferred_sync: Option<DeferredSync>,
    composition: Composition,
    composition_restarts: VecDeque<Timer>,
    timer_order: u64,
    last_host_time: Duration,
    pub(super) owner: Arc<()>,
    next_query: u64,
    ready: CompletionSession,
    anchor: Option<usize>,
    shown_at: Option<Duration>,
    disabled: bool,
}

struct Source {
    callback: Callback,
    phase: Phase,
}

struct Detached {
    callback: Callback,
    running: Running,
}

#[derive(Clone)]
pub enum CompletionProvider {
    Sync(CompletionSource),
    SyncWithHooks(CompletionSourceWithHooks),
    Deferred(DeferredCompletionSource),
}

type Callback = CompletionProvider;

impl CompletionProvider {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Sync(a), Self::Sync(b)) => Arc::ptr_eq(a, b),
            (Self::SyncWithHooks(a), Self::SyncWithHooks(b)) => Arc::ptr_eq(a, b),
            (Self::Deferred(a), Self::Deferred(b)) => Arc::ptr_eq(&a.0, &b.0),
            _ => false,
        }
    }

    fn query_sync(
        &self,
        state: &EditorState,
        explicit: bool,
    ) -> Result<Option<Arc<CompletionResultWithHooks>>, EditError> {
        let pos = cursor(state);
        match self {
            Self::Sync(callback) => {
                Ok(callback(state, pos, explicit)?.map(|result| Arc::new(result.into())))
            }
            Self::SyncWithHooks(callback) => callback(state, pos, explicit),
            Self::Deferred(_) => unreachable!("not a synchronous source"),
        }
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Pending {
        explicit: bool,
    },
    Running(Running),
    Active(Active),
}

struct Running {
    request: CompletionRequest,
    updates: Vec<(SourceUpdate, ChangeDesc)>,
    updates_seen: usize,
    started: Duration,
    abort_on_doc_change: bool,
    // The registered source's pending flag and its explicit value. A busy
    // callback need not be pending, for example after removal and re-add.
    requested: Option<bool>,
    // A close or start command invalidates the old result without canceling it.
    dismissed: bool,
    order: u64,
    // Outer None means in flight. Some(None) is a settled miss.
    reply: Option<Option<Arc<CompletionResultWithHooks>>>,
}

impl Running {
    fn past_update_limit(&self, now: Duration) -> bool {
        self.updates_seen >= 50 && now.saturating_sub(self.started) > Duration::from_secs(1)
    }

    fn supersede(&mut self, requested: Option<bool>) {
        self.updates_seen = self.updates_seen.saturating_add(1);
        self.requested = requested;
        self.dismissed = true;
    }

    fn abort_for_edit(&self, update: &SourceUpdate, changes: &ChangeDesc) -> bool {
        update.kind == Interaction::Reset
            || !changes.is_empty()
                && (!update.kind.simple()
                    || self.abort_on_doc_change
                    || self.request.abort_on_change())
    }

    fn observe_update(&mut self, update: &SourceUpdate, changes: &ChangeDesc) {
        self.updates_seen = self.updates_seen.saturating_add(1);
        if update.kind.simple() && !self.dismissed {
            self.updates.push((update.clone(), changes.clone()));
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.reply.is_none() {
            self.request.abort();
        }
    }
}

#[derive(Clone)]
struct Active {
    result: Arc<CompletionResultWithHooks>,
    range: Range<usize>,
    limit: usize,
    explicit: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Interaction {
    Typing,
    Backward,
    Reset,
    Other,
}

impl Interaction {
    fn simple(self) -> bool {
        matches!(self, Self::Typing | Self::Backward)
    }
}

#[derive(Clone)]
struct SourceUpdate {
    state: EditorState,
    previous_pos: usize,
    kind: Interaction,
    activate: bool,
}

fn classify(
    kind: Interaction,
    typing: bool,
    picked: Option<&PickedCompletion>,
    callback: Option<&Activate>,
) -> (Interaction, bool) {
    if picked.is_some_and(|item| callback.is_some_and(|predicate| predicate(item))) {
        (Interaction::Reset, true)
    } else {
        (kind, typing)
    }
}

impl Phase {
    fn is_pending(&self) -> bool {
        match self {
            Self::Pending { .. } => true,
            Self::Running(running) => running.requested.is_some(),
            _ => false,
        }
    }

    fn is_idle(&self) -> bool {
        !self.is_pending() && !matches!(self, Self::Active(_))
    }

    fn update(self, update: &SourceUpdate, changes: &ChangeDesc) -> Result<Self, EditError> {
        let state = &update.state;
        let kind = update.kind;
        let pos = cursor(state);
        let touches = |range| changes.touches_range(range) != RangeTouch::None;
        let retry = || {
            if update.activate {
                Self::Pending { explicit: false }
            } else {
                Self::Idle
            }
        };
        if kind == Interaction::Reset {
            if let Self::Running(running) = &self {
                running.request.abort();
            }
            return Ok(retry());
        }
        let mut active = match self {
            Self::Active(active) => active,
            Self::Running(mut running) => {
                if kind == Interaction::Other && touches(pos..pos) {
                    running.request.abort();
                    return Ok(retry());
                }
                if running.abort_for_edit(update, changes) {
                    running.request.abort();
                    return Ok(running
                        .requested
                        .map_or_else(retry, |explicit| Self::Pending { explicit }));
                }
                if update.activate {
                    running.requested.get_or_insert(false);
                }
                return Ok(Self::Running(running));
            }
            Self::Pending { .. } if kind == Interaction::Other && touches(pos..pos) => {
                return Ok(retry());
            }
            Self::Idle => return Ok(retry()),
            pending => return Ok(pending),
        };
        if kind == Interaction::Other && touches(active.range.clone()) {
            return Ok(retry());
        }
        // Map the payload before checking the caret or validity. Mapping the
        // payload does not replace the range the driver tracks independently.
        if !changes.is_empty()
            && let Some(hook) = &active.result.map
        {
            let Some(result) = hook(&active.result, changes) else {
                return Ok(retry());
            };
            active.result = result;
        }
        let from = map(changes, active.range.start, Assoc::Before);
        let to = map(changes, active.range.end, Assoc::After);
        if kind.simple()
            && (pos > to
                || kind == Interaction::Backward
                    && (update.previous_pos == active.range.start || pos < active.limit))
        {
            return Ok(retry());
        }
        active.range = from..to;
        active.limit = map(changes, active.limit, Assoc::Before);
        if kind.simple()
            && !active
                .result
                .result
                .is_valid_for(state, active.range.clone())?
        {
            let context = CompletionUpdateContext {
                state,
                position: pos,
                explicit: false,
            };
            let Some(result) = active
                .result
                .update
                .as_ref()
                .and_then(|hook| hook(&active.result, active.range.clone(), context))
            else {
                return Ok(Self::Pending {
                    explicit: active.explicit,
                });
            };
            active.range = result_range(&result.result, state)?;
            active.result = result;
        }
        Ok(Self::Active(active))
    }
}

impl CompletionSourceSession {
    /// Use the supplied comparator for score ties, as with
    /// [`CompletionSession::publish`]. No locale collation is provided.
    pub fn new(
        state: &EditorState,
        config: CompletionSourceConfig,
        compare: impl Fn(&Completion<'_>, &Completion<'_>) -> Ordering + Send + Sync + 'static,
    ) -> Result<Self, EditError> {
        activation(state)?;
        let base_config = config;
        let config = super::config_utf16::apply(state, config)?;
        let mut session = Self::empty(state, base_config, config, Box::new(compare));
        session.sources = callbacks(state)?
            .into_iter()
            .map(|callback| Source {
                callback,
                phase: Phase::Idle,
            })
            .collect();
        Ok(session)
    }

    fn empty(
        state: &EditorState,
        base_config: CompletionSourceConfig,
        config: CompletionSourceConfig,
        compare: Box<Compare>,
    ) -> Self {
        Self {
            state: state.clone(),
            base_config,
            config,
            compare,
            sources: Vec::new(),
            detached: Vec::new(),
            displayed_sources: Vec::new(),
            start_queued: false,
            query_timer: None,
            deferred_sync: None,
            composition: Composition::None,
            composition_restarts: VecDeque::new(),
            timer_order: 0,
            last_host_time: Duration::ZERO,
            owner: Arc::new(()),
            next_query: 0,
            ready: CompletionSession::new(config.select_on_open),
            anchor: None,
            shown_at: None,
            disabled: false,
        }
    }

    /// Coordinate source replies using `update_sync_time` (100 ms by default
    /// in CodeMirror). The clock supplies the time when `resolve` receives a
    /// reply. Use the same monotonic time origin for `poll`, `update`,
    /// `start_completion`, and `composition_end`. After each action, recheck
    /// [`Self::deadline`].
    ///
    /// The first reply waits at most one interval for the other in-flight
    /// requests. The last reply publishes without waiting for the timer.
    /// Synchronous replies, including misses, use the same deadline and replay
    /// accepted edits before publication. A refresh of a disabled list can
    /// also start an interval before any reply.
    pub fn new_with_deferred_sync(
        state: &EditorState,
        config: CompletionSourceConfig,
        compare: impl Fn(&Completion<'_>, &Completion<'_>) -> Ordering + Send + Sync + 'static,
        update_sync_time: Duration,
        clock: impl Fn() -> Duration + Send + Sync + 'static,
    ) -> Result<Self, EditError> {
        let mut session = Self::new(state, config, compare)?;
        session.deferred_sync = Some(DeferredSync {
            interval: update_sync_time,
            clock: Box::new(clock),
            timers: PublicationTimers::new(),
        });
        Ok(session)
    }

    pub(super) fn set_sync_interval(&mut self, interval: Duration) {
        if let Some(sync) = &mut self.deferred_sync {
            sync.interval = interval;
        }
    }

    /// Whether this driver has observed the exact accepted editor snapshot.
    pub fn is_current(&self, state: &EditorState) -> bool {
        self.state.same_snapshot(state)
    }

    /// Whether the current ordered provider list is nonempty.
    pub fn has_sources(&self) -> bool {
        !self.sources.is_empty()
    }

    pub fn status(&self) -> CompletionStatus {
        if self.pending() {
            CompletionStatus::Pending
        } else if self.ready().is_some() {
            CompletionStatus::Active
        } else {
            CompletionStatus::Inactive
        }
    }

    /// Enabled rows and picks for the current snapshot. A pending source can
    /// disable the list until the next batch. Use [`Self::displayed_rows`] and
    /// [`Self::accept_pointer`] for retained rows. Read-only states decline keyboard acceptance.
    pub fn ready(&self) -> Option<&CompletionSession> {
        (!self.disabled && self.ready.is_open_for(&self.state)).then_some(&self.ready)
    }

    /// Read the current list for a keyboard pick after the supplied delay.
    /// Use [`super::session::DEFAULT_INTERACTION_DELAY`] for the stock value.
    /// A retained list keeps its opening time when disabled and re-enabled.
    /// Pointer and commit-key actions can use [`Self::ready`] without waiting.
    /// Use the same monotonic clock as query and publication actions.
    pub fn keyboard_ready(
        &self,
        now: Duration,
        interaction_delay: Duration,
    ) -> Option<&CompletionSession> {
        if now.saturating_sub(self.shown_at?) < interaction_delay {
            return None;
        }
        self.ready()
    }

    /// Move the selection by option or page after the keyboard delay. Pass
    /// zero visible rows when the host has no mounted list to measure.
    pub fn move_keyboard_selection(
        &mut self,
        forward: bool,
        step: CompletionStep,
        now: Duration,
        interaction_delay: Duration,
    ) -> bool {
        if self.keyboard_ready(now, interaction_delay).is_none() {
            return false;
        }
        match step {
            CompletionStep::Option => self.ready.move_selection(forward),
            CompletionStep::Page(visible) => self
                .ready
                .move_selection_page(forward, (visible != 0).then_some(visible)),
        }
    }

    /// Move within an available list without a keyboard delay. A disabled or
    /// unavailable list declines.
    pub fn move_selection(&mut self, forward: bool) -> bool {
        self.ready().is_some() && self.ready.move_selection(forward)
    }

    /// Move by the supplied number of visible rows and clamp at the ends.
    pub fn move_selection_page(&mut self, forward: bool, visible_rows: Option<usize>) -> bool {
        self.ready().is_some() && self.ready.move_selection_page(forward, visible_rows)
    }

    /// Rows for the host to display, including while [`Self::ready`] is
    /// unavailable during a refresh. A row's range is from its publication.
    /// Keep its `Arc` to pass the exact row to [`Self::accept_pointer`].
    pub fn displayed_rows(&self) -> &[Arc<CompletionRow>] {
        self.ready.rows()
    }

    /// The global index painted as selected, including on a disabled dialog.
    pub fn displayed_selection(&self) -> Option<usize> {
        self.ready.selected_index()
    }

    /// Identity of the options used to build the rendered list. A disabled
    /// list retains the previous identity until a result replaces it.
    pub fn displayed_publication(&self) -> Option<&super::utf16::PublishedOptions> {
        self.ready.publication()
    }

    /// Global row indices in the mounted list. Keep this window when the
    /// selection is cleared or moves within it.
    pub fn displayed_window(&self) -> Range<usize> {
        self.ready.render_window()
    }

    /// UTF-16 tooltip position. Includes sources with no ranked options.
    pub fn popup_anchor(&self) -> Option<usize> {
        self.anchor
    }

    /// Prepare a text pick for a displayed row without the keyboard delay.
    /// Use the row's original item and its source's current replacement range,
    /// even while the list is disabled and the result no longer lists that item.
    /// Decline if the row is no longer displayed, its source has no active
    /// result, or the state is not the current snapshot. Like the pinned row
    /// listener, this explicit pointer action does not check the keyboard read-only policy.
    /// Apply the returned transaction and forward the accepted step as usual.
    pub fn accept_pointer<'a>(
        &self,
        state: &'a EditorState,
        row: &CompletionRow,
    ) -> Result<Option<PreparedTransaction<'a>>, EditError> {
        self.accept_pointer_with_action(state, row, &[], |_| Ok(CompletionAction::Text))
    }

    /// Like [`Self::accept_pointer`], but resolve a native action after checking
    /// eligibility. The resolver sees the displayed row, not the current result.
    /// The transaction gets the picked item, `input.complete`, and the supplied
    /// annotations before filters run.
    pub fn accept_pointer_with_action<'a>(
        &self,
        state: &'a EditorState,
        row: &CompletionRow,
        annotations: &[Annotation],
        resolve: impl FnOnce(&CompletionRow) -> Result<CompletionAction, EditError>,
    ) -> Result<Option<PreparedTransaction<'a>>, EditError> {
        if !self.is_current(state) {
            return Ok(None);
        }
        let Some(index) = self
            .displayed_rows()
            .iter()
            .position(|displayed| std::ptr::eq(displayed.as_ref(), row))
        else {
            return Ok(None);
        };
        // Ranking can deduplicate a shared item. Only the winning source may
        // supply the replacement range, even if another source has that item.
        let Some(active) = self.active_for(&self.displayed_sources[index]) else {
            return Ok(None);
        };
        prepare_action(state, row, active.range.clone(), annotations, resolve(row)?)
    }

    /// Request explicit completion, even in a read-only state. Start available
    /// sources after 50 ms. A busy source is not called again until the old
    /// request settles or reaches the update limit. Its result cannot reopen
    /// the old list. Return false if no typed source is registered.
    pub fn start_completion(&mut self, now: Duration) -> bool {
        self.request_start(now, true)
    }

    /// Begin tracking composition when the host reports its start. Continue
    /// to forward accepted steps through [`Self::update`].
    pub fn composition_start(&mut self) {
        self.composition = Composition::Started;
    }

    /// End composition when the host reports its end. If a separate step set
    /// the selection after the last typing step, queue an implicit restart in
    /// 20 ms, even when typing activation is off. The restart uses the 50 ms
    /// start delay for available sources. A busy source's result is discarded
    /// when processed and starts a fresh request immediately. A miss leaves
    /// the source pending without a new timer. If the restart exceeds 50
    /// counted updates and the request is more than one second old, cancel it
    /// and use the 50 ms start delay. Drive both timers through
    /// [`Self::deadline`] and [`Self::poll`].
    pub fn composition_end(&mut self, now: Duration) {
        self.last_host_time = now;
        if self.composition == Composition::MovedAfterTyping {
            self.composition_restarts.push_back(Timer::arm(
                now.saturating_add(Duration::from_millis(20)),
                &mut self.timer_order,
            ));
        }
        self.composition = Composition::None;
    }

    fn request_start(&mut self, now: Duration, explicit: bool) -> bool {
        self.last_host_time = now;
        if self.sources.is_empty() {
            return false;
        }
        self.start_queued = true;
        for source in &mut self.sources {
            if let Phase::Running(running) = &mut source.phase
                && !running.past_update_limit(now)
            {
                running.supersede(Some(explicit));
            } else {
                if let Phase::Running(running) = &source.phase {
                    running.request.abort();
                }
                source.phase = Phase::Pending { explicit };
            }
        }
        self.detached.retain_mut(|source| {
            let running = &mut source.running;
            if running.past_update_limit(now) {
                running.request.abort();
                return false;
            }
            running.supersede(None);
            true
        });
        self.disabled = !self.ready.rows().is_empty();
        self.schedule(now);
        true
    }

    /// Dismiss available or pending completion using the supplied clock, or
    /// the last reported host time. Only the slow-query update limit cancels work.
    /// Its reply cannot reopen the list. Drop the session to cancel requests
    /// that have not settled. If an explicit-start timer was canceled before
    /// it fired, the next batch still uses the 50 ms delay, but an implicit
    /// request stays implicit. A queued composition restart is not dismissed.
    pub fn close_completion(&mut self) -> bool {
        let now = self
            .deferred_sync
            .as_ref()
            .map_or(self.last_host_time, |sync| (sync.clock)());
        self.close_completion_at(now)
    }

    /// Dismiss at a known time. Like other visible transactions, closing can
    /// abort a query when it has seen 50 updates and is over one second old.
    pub fn close_completion_at(&mut self, now: Duration) -> bool {
        self.last_host_time = now;
        if self.status() == CompletionStatus::Inactive {
            return false;
        }
        let dismiss = |running: &mut Running| {
            if running.past_update_limit(now) {
                running.request.abort();
                false
            } else {
                running.supersede(None);
                true
            }
        };
        for source in &mut self.sources {
            if let Phase::Running(running) = &mut source.phase
                && !dismiss(running)
            {
                source.phase = Phase::Idle;
            }
        }
        self.detached
            .retain_mut(|source| dismiss(&mut source.running));
        self.dismiss();
        true
    }

    /// Forward an accepted step, not a proposal. Typing is identified by
    /// `input.type` (including subtypes) on the resolved transaction. Reject
    /// steps that do not start at this session's exact snapshot.
    pub fn update(&mut self, step: &TransactionStep, now: Duration) -> Result<(), EditError> {
        if !step.start().same_snapshot(&self.state) {
            return Err(EditError::MismatchedSnapshot);
        }
        self.last_host_time = now;
        let tr = step.transaction();
        let state = &tr.state;
        self.state = state.clone();
        self.config = super::config_utf16::apply(state, self.base_config)?;
        self.ready.select_on_open = self.config.select_on_open;
        let callback = match activation(state) {
            Ok(callback) => callback,
            Err(error) => {
                self.cancel();
                self.sources.clear();
                return Err(error);
            }
        };
        let picked = tr
            .is_user_event("input.complete")
            .then(|| tr.annotation(picked_completion()))
            .flatten();
        let kind = if tr.is_user_event("input.type") {
            Interaction::Typing
        } else if tr.is_user_event("delete.backward") {
            Interaction::Backward
        } else if step.selection_set() {
            Interaction::Reset
        } else {
            Interaction::Other
        };
        let typing = kind == Interaction::Typing && self.config.activate_on_typing;
        let result = self.update_sources(
            &SourceStep {
                previous_pos: cursor(step.start()),
                changes: step.changes().desc(),
                selection_set: step.selection_set(),
                effects: &tr.effects,
            },
            kind,
            || classify(kind, typing, picked, callback.as_ref()),
            Some(now),
        );
        if result.is_err() {
            self.cancel();
        }
        result.map(|_| ())
    }

    fn update_sources(
        &mut self,
        step: &SourceStep<'_>,
        kind: Interaction,
        mut classify: impl FnMut() -> (Interaction, bool),
        worker_time: Option<Duration>,
    ) -> Result<bool, EditError> {
        let mut previous = std::mem::take(&mut self.sources);
        let callbacks = callbacks(&self.state)?;
        let changes = step.changes;
        self.anchor = self.anchor.map(|pos| map(changes, pos, Assoc::Before));
        self.ready.render_limit =
            super::display_utf16::display_settings(&self.state)?.max_rendered_options;
        let state = self.state.clone();
        let mut update = || {
            let (kind, activate) = classify();
            SourceUpdate {
                state: state.clone(),
                previous_pos: step.previous_pos,
                kind,
                activate,
            }
        };
        let same_sources = same_callbacks(previous.iter().map(|s| &s.callback), callbacks.iter());
        let previous_results = active_results(&previous).cloned().collect::<Vec<_>>();
        let was_engaged = previous.iter().any(|source| !source.phase.is_idle());
        let mut activated = false;
        for callback in callbacks {
            let before =
                if let Some(source) = previous.iter_mut().find(|s| s.callback.same(&callback)) {
                    std::mem::take(&mut source.phase)
                } else if let Some(index) = self
                    .detached
                    .iter()
                    .position(|s| s.callback.same(&callback))
                {
                    let mut running = self.detached.swap_remove(index).running;
                    running.requested = was_engaged.then_some(false);
                    Phase::Running(running)
                } else if was_engaged {
                    Phase::Pending { explicit: false }
                } else {
                    Phase::Idle
                };
            let was_idle = before.is_idle();
            let phase = before.update(&update(), changes)?;
            activated |= was_idle && phase.is_pending();
            self.sources.push(Source { callback, phase });
        }
        for Source { callback, phase } in previous {
            if let Phase::Running(mut running) = phase {
                running.requested = None;
                self.detached.push(Detached { callback, running });
            }
        }
        let same_results = active_results(&self.sources)
            .map(Arc::as_ptr)
            .eq(previous_results.iter().map(Arc::as_ptr));
        let rebuild = step.selection_set
            || !same_results
            || self.sources.iter().any(|s| {
                matches!(&s.phase, Phase::Active(a) if changes.touches_range(a.range.clone()) != RangeTouch::None)
            });
        let notify = !same_sources
            || rebuild
            || !changes.is_empty()
            || activated
            || kind.simple() && !previous_results.is_empty();
        if notify && let Some(now) = worker_time {
            self.observe_update(step, &update(), changes, now);
        }
        let selection_effects = step.effects.iter().filter_map(|effect| effect.get(&SELECT));
        let selection_only = !notify && selection_effects.clone().next().is_some();
        let pending = self.pending();
        if pending && rebuild && !self.ready.rows().is_empty() {
            // Hide retained rows from ready-list commands while the batch is pending.
            self.disabled = true;
        } else if !pending && self.disabled && !rebuild {
            self.dismiss();
        } else if (!pending || !self.disabled) && (rebuild || !self.rebind_rows(selection_only)) {
            // Rebind visible rows without restoring a cleared selection when
            // the pin would keep its previous dialog.
            let keep_clear =
                !rebuild && !self.ready.rows().is_empty() && self.ready.selected_index().is_none();
            self.publish_rows(
                worker_time.unwrap_or_default(),
                worker_time.is_none() || self.deferred_sync.is_some(),
            )?;
            if keep_clear {
                self.ready.set_selected_index(None);
            }
        }
        // Effects apply after the dialog update. Even a disabled dialog can
        // change selection, and each effective change makes this update visible
        // to the query scheduler. Repeating or rejecting an index is inert.
        let mut selection_changed = false;
        for index in selection_effects {
            if self.ready.selected_index() != *index && self.ready.set_selected_index(*index) {
                selection_changed = true;
            }
        }
        if selection_changed
            && !notify
            && let Some(now) = worker_time
        {
            self.observe_update(step, &update(), changes, now);
        }
        Ok(notify || selection_changed)
    }

    fn observe_update(
        &mut self,
        step: &SourceStep<'_>,
        update: &SourceUpdate,
        changes: &ChangeDesc,
        now: Duration,
    ) {
        self.observe_running(Some((update, changes)), now);
        self.schedule(now);
        if self.composition != Composition::None {
            if update.kind == Interaction::Typing {
                self.composition = Composition::Typed;
            } else if self.composition == Composition::Typed && step.selection_set {
                self.composition = Composition::MovedAfterTyping;
            }
        }
    }

    // A visible publication counts as a transaction on every remaining query,
    // but it does not change the text or caret to replay against its reply.
    fn observe_running(&mut self, edit: Option<(&SourceUpdate, &ChangeDesc)>, now: Duration) {
        let observe = |running: &mut Running| {
            if let Some((update, changes)) = edit {
                running.observe_update(update, changes);
            } else {
                running.updates_seen = running.updates_seen.saturating_add(1);
            }
        };
        for source in &mut self.sources {
            let Phase::Running(running) = &mut source.phase else {
                continue;
            };
            if running.past_update_limit(now) {
                running.request.abort();
                source.phase = running
                    .requested
                    .map_or(Phase::Idle, |explicit| Phase::Pending { explicit });
            } else {
                observe(running);
            }
        }
        self.detached.retain_mut(|source| {
            let running = &mut source.running;
            if edit.is_some_and(|(update, changes)| running.abort_for_edit(update, changes))
                || running.past_update_limit(now)
            {
                running.request.abort();
                return false;
            }
            observe(running);
            true
        });
    }

    fn next_timer(&self) -> Option<Timer> {
        self.query_timer
            .into_iter()
            .chain(self.publication_timer())
            .chain(self.composition_restarts.front().copied())
            .min()
    }

    /// The next deadline for a query, publication, or composition restart, or
    /// `None` when there is no timer to run.
    pub fn deadline(&self) -> Option<Duration> {
        self.next_timer().map(|timer| timer.due)
    }

    /// Run the next due timer. Return whether a timer ran. Recheck
    /// [`Self::deadline`] after a timer runs. Delays start from the supplied
    /// time. Errors and invalid ranges close the session.
    pub fn poll(&mut self, now: Duration) -> Result<bool, EditError> {
        self.last_host_time = now;
        let Some(timer) = self.next_timer().filter(|timer| timer.due <= now) else {
            return Ok(false);
        };
        let result = if self.composition_restarts.front() == Some(&timer) {
            self.composition_restarts.pop_front();
            self.request_start(now, false);
            Ok(())
        } else if self.publication_timer() == Some(timer) {
            self.deferred_sync.as_mut().unwrap().timers.fire(timer);
            self.flush_replies(now)
        } else {
            self.query_timer = None;
            self.start_queued = false;
            self.run_batch(now).and_then(|ran_sync| {
                if self.deferred_sync.is_none() {
                    return self.publish(now);
                }
                if self.disabled {
                    self.arm_publication(now);
                }
                if ran_sync && !self.wait_for_replies(now) {
                    self.flush_replies(now)?;
                }
                Ok(())
            })
        };
        if result.is_err() {
            self.cancel();
        }
        result.map(|()| true)
    }

    /// Deliver a deferred reply on the session owner. Return false for a
    /// canceled, foreign, or already settled request, even if its reply is an
    /// error. A reply can still settle after its source is removed. A result
    /// from a source that is absent at publication does not add rows. A
    /// current error or invalid range closes the session.
    ///
    /// Replay accepted typing and backspacing using the same range and validity
    /// rules as a synchronous result. Replay runs on arrival by default and on
    /// publication with [`Self::new_with_deferred_sync`]. If replay invalidates
    /// a nonempty result, hand off a fresh request immediately. A miss that
    /// predates new activating input retries by default, but stays pending
    /// without a new timer when coordinating deferred replies.
    /// If completion was activated again after dismissal, a discarded nonempty
    /// reply starts the new query immediately. An empty reply leaves it pending
    /// without scheduling a timer. Without a supplied clock, use the latest
    /// reported host time for requests and lists created while processing a
    /// reply. Use [`Self::resolve_with_hooks_at`] to supply the reply time.
    pub fn resolve(
        &mut self,
        request: &CompletionRequest,
        reply: Result<Option<CompletionSourceResult>, EditError>,
    ) -> Result<bool, EditError> {
        self.resolve_with_hooks(
            request,
            reply.map(|result| result.map(|r| Arc::new(r.into()))),
        )
    }

    /// Like [`Self::resolve`], with optional result hooks. Replay calls these
    /// on the original reply and each successive accepted snapshot, in order.
    /// For superseded requests, replay stops at dismissal or restart. Canceled
    /// or settled requests do not run hooks.
    pub fn resolve_with_hooks(
        &mut self,
        request: &CompletionRequest,
        reply: Result<Option<Arc<CompletionResultWithHooks>>, EditError>,
    ) -> Result<bool, EditError> {
        self.deliver(request, reply, None)
    }

    /// Deliver a reply at `now` on the same clock as [`Self::poll`]. A list
    /// published by this reply uses that time for its keyboard delay.
    pub fn resolve_with_hooks_at(
        &mut self,
        request: &CompletionRequest,
        reply: Result<Option<Arc<CompletionResultWithHooks>>, EditError>,
        now: Duration,
    ) -> Result<bool, EditError> {
        self.deliver(request, reply, Some(now))
    }

    fn deliver(
        &mut self,
        request: &CompletionRequest,
        reply: Result<Option<Arc<CompletionResultWithHooks>>, EditError>,
        time: Option<Duration>,
    ) -> Result<bool, EditError> {
        let Some((index, running)) = self
            .sources
            .iter_mut()
            .enumerate()
            .filter_map(|(index, source)| match &mut source.phase {
                Phase::Running(running) => Some((Some(index), running)),
                _ => None,
            })
            .chain(self.detached.iter_mut().map(|s| (None, &mut s.running)))
            .find(|(_, r)| r.reply.is_none() && r.request.same_request(request))
        else {
            return Ok(false);
        };
        match reply {
            Ok(reply) => running.reply = Some(reply),
            Err(error) => {
                running.reply = Some(None);
                self.cancel();
                return Err(error);
            }
        }
        let now = time.unwrap_or_else(|| {
            self.deferred_sync
                .as_ref()
                .map_or(self.last_host_time, |sync| (sync.clock)())
        });
        if time.is_some() {
            self.last_host_time = now;
        }
        let result = if self.deferred_sync.is_some() {
            if self.wait_for_replies(now) {
                Ok(())
            } else {
                self.flush_replies(now)
            }
        } else if let Some(index) = index {
            self.apply_reply(index, now).and_then(|publish| {
                if publish || self.disabled {
                    self.publish(now)
                } else {
                    Ok(())
                }
            })
        } else {
            self.discard_detached_replies();
            Ok(())
        };
        if result.is_err() {
            self.cancel();
        }
        result.map(|()| true)
    }

    fn running(&self) -> impl Iterator<Item = &Running> {
        self.sources
            .iter()
            .filter_map(|source| match &source.phase {
                Phase::Running(running) => Some(running),
                _ => None,
            })
            .chain(self.detached.iter().map(|source| &source.running))
    }

    fn discard_detached_replies(&mut self) {
        self.detached.retain(|s| s.running.reply.is_none());
    }

    fn wait_for_replies(&mut self, now: Duration) -> bool {
        let waiting = self.running().any(|r| r.reply.is_none());
        if waiting && !self.deferred_sync.as_ref().unwrap().timers.armed() {
            self.arm_publication(now);
        }
        waiting
    }

    fn flush_replies(&mut self, now: Duration) -> Result<(), EditError> {
        loop {
            self.publish_reply_batch(now)?;
            // A synchronous retry returns immediately, but its reply belongs
            // to the next batch, just like the pin's next Promise callback.
            let retry_settled = self.sources.iter().any(|source| {
                matches!(&source.phase, Phase::Running(running) if running.reply.is_some())
            });
            if !retry_settled || self.wait_for_replies(now) {
                return Ok(());
            }
        }
    }

    fn publish_reply_batch(&mut self, now: Duration) -> Result<(), EditError> {
        self.deferred_sync.as_mut().unwrap().timers.cancel_current();
        self.discard_detached_replies();
        let mut finished = self
            .sources
            .iter()
            .enumerate()
            .filter_map(|(index, source)| match &source.phase {
                Phase::Running(running) if running.reply.is_some() => Some((running.order, index)),
                _ => None,
            })
            .collect::<Vec<_>>();
        // Replay in query start order, not delivery order. Rank in source order.
        finished.sort_unstable();
        let mut published = false;
        for (_, index) in finished {
            published |= self.apply_reply(index, now)?;
        }
        if published || self.disabled {
            self.publish(now)?;
            self.observe_running(None, now);
            // The pin dispatches a state update when it publishes, which
            // re-arms the separate debounce for any providers not yet started.
            self.schedule(now);
        }
        Ok(())
    }

    fn apply_reply(&mut self, index: usize, now: Duration) -> Result<bool, EditError> {
        let source = &mut self.sources[index];
        let Phase::Running(mut running) = std::mem::take(&mut source.phase) else {
            unreachable!("only running requests can settle");
        };
        let reply = running.reply.replace(None).unwrap();
        let request = &running.request;
        let has_result = reply.is_some();
        let phase = initial_result(request.state(), request.explicit(), reply)?;
        let phase = running
            .updates
            .iter()
            .try_fold(phase, |phase, (update, changes)| {
                phase.update(update, changes)
            })?;
        let coordinated = self.deferred_sync.is_some();
        let active = !running.dismissed && matches!(phase, Phase::Active(_));
        let miss = !running.dismissed && !has_result && matches!(phase, Phase::Idle);
        let publish =
            active || running.requested.is_some() && !running.dismissed && (!coordinated || miss);
        source.phase = if active {
            phase
        } else {
            match running.requested {
                None => Phase::Idle,
                Some(_) if miss => Phase::Idle,
                Some(explicit) if !has_result && (coordinated || running.dismissed) => {
                    Phase::Pending { explicit }
                }
                Some(explicit) => start_query(
                    &self.owner,
                    &self.state,
                    &source.callback,
                    explicit,
                    now,
                    &mut self.next_query,
                )?,
            }
        };
        Ok(publish)
    }

    fn run_batch(&mut self, now: Duration) -> Result<bool, EditError> {
        let mut ran_sync = false;
        for source in &mut self.sources {
            let Phase::Pending { explicit } = source.phase else {
                continue;
            };
            let synchronous = !matches!(source.callback, Callback::Deferred(_));
            ran_sync |= synchronous;
            source.phase = if synchronous && self.deferred_sync.is_none() {
                initial_result(
                    &self.state,
                    explicit,
                    source.callback.query_sync(&self.state, explicit)?,
                )?
            } else {
                start_query(
                    &self.owner,
                    &self.state,
                    &source.callback,
                    explicit,
                    now,
                    &mut self.next_query,
                )?
            };
        }
        Ok(ran_sync)
    }

    fn active_for(&self, origin: &Callback) -> Option<&Active> {
        self.sources.iter().find_map(|source| match &source.phase {
            Phase::Active(active) if source.callback.same(origin) => Some(active),
            _ => None,
        })
    }

    // A selection-only effect changes no rows. Also retain existing custom
    // highlights when the update does not require a rebuild.
    fn rebind_rows(&mut self, selection_only: bool) -> bool {
        if self.disabled || self.ready.rows().is_empty() {
            return false;
        }
        let ranges = self
            .displayed_sources
            .iter()
            .map(|origin| self.active_for(origin).map(|active| active.range.clone()))
            .collect::<Option<Vec<_>>>();
        let Some(ranges) = ranges else { return false };
        let renew_handles = !selection_only
            && !self
                .sources
                .iter()
                .any(|s| matches!(&s.phase, Phase::Active(a) if a.result.get_match.is_some()));
        self.ready.rebind(&self.state, ranges, renew_handles);
        true
    }

    fn publish(&mut self, now: Duration) -> Result<(), EditError> {
        self.publish_rows(now, self.deferred_sync.is_some())
    }

    fn publish_rows(&mut self, now: Duration, coordinated: bool) -> Result<(), EditError> {
        let (callbacks, results): (Vec<_>, Vec<_>) = self
            .sources
            .iter()
            .filter_map(|source| match &source.phase {
                Phase::Active(active) => Some((
                    (&source.callback, active.result.get_match.as_deref()),
                    active.result.result.ready_for(active.range.clone()),
                )),
                _ => None,
            })
            .unzip();
        let pending = self.pending();
        let retain = coordinated && pending && !self.ready.rows().is_empty();
        let mut origins = Vec::new();
        let comparator = super::config_utf16::comparator(&self.state)?;
        let rows = project(
            &self.state,
            &results,
            self.config.match_mode,
            |index, item, found| callbacks[index].1.map(|get_match| get_match(item, found)),
            comparator.as_deref().unwrap_or(&*self.compare),
            |index| origins.push(callbacks[index].0.clone()),
        );
        self.ready.render_limit =
            super::display_utf16::display_settings(&self.state)?.max_rendered_options;
        let has_rows = self.ready.set_rows(&self.state, rows, retain)?;
        if has_rows || !retain {
            self.displayed_sources = origins;
        }
        self.disabled = retain && !has_rows;
        if has_rows {
            self.anchor = results.iter().map(|r| r.range.start).min();
            self.shown_at.get_or_insert(now);
        } else if !self.disabled {
            self.anchor = None;
            self.shown_at = None;
        }
        if !has_rows && !pending {
            self.dismiss();
        }
        Ok(())
    }

    fn publication_timer(&self) -> Option<Timer> {
        self.deferred_sync
            .as_ref()
            .and_then(|sync| sync.timers.next())
    }

    fn arm_publication(&mut self, now: Duration) {
        let sync = self.deferred_sync.as_mut().unwrap();
        sync.timers.arm(Timer::arm(
            now.saturating_add(sync.interval),
            &mut self.timer_order,
        ));
    }

    fn schedule(&mut self, now: Duration) {
        self.query_timer = self
            .sources
            .iter()
            .any(|s| matches!(s.phase, Phase::Pending { .. }))
            .then(|| {
                let delay = if self.start_queued {
                    Duration::from_millis(50)
                } else {
                    self.config.typing_delay
                };
                Timer::arm(now.saturating_add(delay), &mut self.timer_order)
            });
    }

    fn pending(&self) -> bool {
        self.sources.iter().any(|s| s.phase.is_pending())
    }

    fn dismiss(&mut self) {
        self.clear_list();
        for source in &mut self.sources {
            if !matches!(source.phase, Phase::Running(_)) {
                source.phase = Phase::Idle;
            }
        }
        // A pending publication timer survives dismissal. A later batch may
        // settle before it fires and publish at the original deadline.
    }

    fn cancel(&mut self) {
        self.clear_list();
        self.composition = Composition::None;
        self.composition_restarts.clear();
        self.detached.clear();
        for source in &mut self.sources {
            source.phase = Phase::Idle;
        }
        if let Some(sync) = &mut self.deferred_sync {
            sync.timers = PublicationTimers::new();
        }
    }

    fn clear_list(&mut self) {
        self.query_timer = None;
        self.ready.close();
        self.anchor = None;
        self.displayed_sources.clear();
        self.shown_at = None;
        self.disabled = false;
    }
}

fn initial_result(
    state: &EditorState,
    explicit: bool,
    result: Option<Arc<CompletionResultWithHooks>>,
) -> Result<Phase, EditError> {
    let Some(result) = result else {
        return Ok(Phase::Idle);
    };
    let range = result_range(&result.result, state)?;
    let limit = cursor(state).min(range.start.saturating_add(usize::from(!explicit)));
    Ok(Phase::Active(Active {
        result,
        range,
        limit,
        explicit,
    }))
}

fn result_range(
    result: &CompletionSourceResult,
    state: &EditorState,
) -> Result<Range<usize>, EditError> {
    let range = result.from..result.to.unwrap_or_else(|| cursor(state));
    if range.start > range.end || range.end > state.text().len() {
        return Err(EditError::InvalidRange);
    }
    Ok(range)
}

fn start_query(
    owner: &Arc<()>,
    state: &EditorState,
    callback: &Callback,
    explicit: bool,
    now: Duration,
    next_query: &mut u64,
) -> Result<Phase, EditError> {
    let request = CompletionRequest::new(state, cursor(state), explicit, owner.clone());
    let (reply, abort_on_doc_change) = match callback {
        Callback::Deferred(callback) => {
            (callback.0.start)(request.clone());
            (None, callback.0.abort_on_doc_change)
        }
        _ => (Some(callback.query_sync(state, explicit)?), false),
    };
    let order = *next_query;
    *next_query = next_query.wrapping_add(1);
    Ok(Phase::Running(Running {
        request,
        updates: Vec::new(),
        updates_seen: 0,
        started: now,
        abort_on_doc_change,
        requested: Some(explicit),
        dismissed: false,
        order,
        reply,
    }))
}

type Overrides = Arc<[CompletionProvider]>;
static OVERRIDE: LazyLock<Facet<Overrides, Vec<Overrides>>> = LazyLock::new(Facet::collect);

/// Replace positional sources. An empty list suppresses all sources. Use the
/// same list allocation for equivalent bindings in different extensions.
pub fn override_completion_sources(sources: Arc<[CompletionProvider]>) -> Extension {
    OVERRIDE.of(sources)
}

/// Use one deferred provider instead of positional language data. Removing
/// this extension restores the positional providers on the next view update.
pub fn override_deferred_completion_source(source: DeferredCompletionSource) -> Extension {
    override_completion_sources(Arc::from([Callback::Deferred(source)]))
}

fn callbacks(state: &EditorState) -> Result<Vec<Callback>, EditError> {
    let overrides = state.facet(&OVERRIDE)?;
    if let Some(source) = overrides.first() {
        if overrides.iter().any(|other| !Arc::ptr_eq(source, other)) {
            return Err(ConfigurationError::InvalidFieldData.into());
        }
        return Ok(source.to_vec());
    }
    let mut unique: Vec<Callback> = Vec::new();
    for data in state.language_data_objects(cursor(state), Assoc::Before)? {
        let callback = if let Some(sync) = data.get::<CompletionSource>("autocomplete") {
            Callback::Sync(sync.clone())
        } else if let Some(sync) = data.get::<CompletionSourceWithHooks>("autocomplete") {
            Callback::SyncWithHooks(sync.clone())
        } else if let Some(deferred) = data.get::<DeferredCompletionSource>("autocomplete") {
            Callback::Deferred(deferred.clone())
        } else {
            continue;
        };
        if !unique.iter().any(|source| source.same(&callback)) {
            unique.push(callback);
        }
    }
    Ok(unique)
}

fn active_results(sources: &[Source]) -> impl Iterator<Item = &Arc<CompletionResultWithHooks>> {
    sources.iter().filter_map(|s| match &s.phase {
        Phase::Active(active) => Some(&active.result),
        _ => None,
    })
}

fn same_callbacks<'a>(
    mut a: impl Iterator<Item = &'a Callback>,
    mut b: impl Iterator<Item = &'a Callback>,
) -> bool {
    loop {
        match (a.next(), b.next()) {
            (Some(a), Some(b)) if a.same(b) => (),
            (None, None) => return true,
            _ => return false,
        }
    }
}

fn cursor(state: &EditorState) -> usize {
    state.selection().main().from()
}

fn map(changes: &ChangeDesc, pos: usize, assoc: Assoc) -> usize {
    changes
        .map_pos(pos, assoc, MapMode::Simple)
        .expect("validated position")
}
