//! Native completion source scheduling and result lifetimes.
//! Based on `@codemirror/autocomplete` 6.20.4. See `docs/licenses/codemirror-autocomplete.txt`.

use std::{
    cmp::Ordering as SortOrder,
    collections::{HashMap, HashSet, VecDeque},
    num::NonZeroUsize,
    ops::Range,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};

use crate::{
    AnnotationType, Assoc, ChangeDesc, EditError, EditorState, MapMode, RangeTouch, StateEffect,
    StateEffectType, Transaction, line_projection::EditorOffsets,
};

use super::{
    CompletionResult, MatchMode, insert_completion_text,
    ranking::{compare_completions, rank},
};

mod callbacks;
mod context;
mod language_sources;
pub(super) mod publication;
use publication::PublicationTimers;
mod render;
mod result;
mod source;
use callbacks::{ACTIVATION, ActivateOnCompletion, COMPARISON, CompareCompletions};
pub use callbacks::{activate_on_completion, compare_completion_ties};
pub use context::{CompletionNode, QueryToken, if_in, if_not_in};
pub use language_sources::{LanguageCompletionSources, StateCompletionSource};
pub(crate) use render::window_around;
pub use render::{CompletionRenderPlan, CompletionRenderRow};
pub use result::{CompletionItem, SourceResult};
pub use source::{ListSource, QueryMatch, complete_any_word};

const CANCELLED: u8 = 1;
const ABORT_ON_CHANGE: u8 = 2;
const START_DELAY: Duration = Duration::from_millis(50);
const COMPOSITION_END_DELAY: Duration = Duration::from_millis(20);
const MAX_UPDATES: usize = 50;
const MIN_ABORT_TIME: Duration = Duration::from_secs(1);

static PICKED_COMPLETION: LazyLock<AnnotationType<CompletionItem>> =
    LazyLock::new(AnnotationType::new);

/// Identifies the item picked by an `input.complete` transaction. Native text
/// picks attach this annotation. Custom apply functions can attach it themselves.
pub fn picked_completion() -> &'static AnnotationType<CompletionItem> {
    &PICKED_COMPLETION
}

static SET_SELECTED: LazyLock<StateEffectType<Option<usize>>> = LazyLock::new(StateEffectType::new);

/// Select an index in the popup after the accepted transaction updates the
/// list. Attach the effect with [`Transaction::with_effects`] and forward the
/// accepted transaction through [`CompletionSession::update_after_apply`].
/// Pass `None` to clear the selection. If there is no popup or the index is
/// out of range, the effect does nothing. A disabled popup stores the choice
/// but still hides it from public selection queries.
pub fn set_selected_completion_effect(index: Option<usize>) -> StateEffect {
    SET_SELECTED.of(index)
}

/// The host uses this key to identify a registered provider across updates.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SourceId(pub u64);

/// A cancellable request. Run the source on this immutable document snapshot.
#[derive(Clone, Debug)]
pub struct CompletionQuery {
    source: SourceId,
    serial: u64,
    state: EditorState,
    pub position: usize,
    pub explicit: bool,
    flags: Arc<AtomicU8>,
}

impl CompletionQuery {
    pub fn source(&self) -> SourceId {
        self.source
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    pub fn is_cancelled(&self) -> bool {
        self.flags.load(Ordering::Acquire) & CANCELLED != 0
    }

    /// Ask the host to cancel this query on the next document change.
    pub fn abort_on_document_change(&self) {
        self.flags.fetch_or(ABORT_ON_CHANGE, Ordering::Release);
    }

    fn wants_abort_on_change(&self) -> bool {
        self.flags.load(Ordering::Acquire) & ABORT_ON_CHANGE != 0
    }

    fn cancel(&self) {
        self.flags.fetch_or(CANCELLED, Ordering::Release);
    }

    fn matches(&self, other: &Self) -> bool {
        self.source == other.source
            && self.serial == other.serial
            && Arc::ptr_eq(&self.flags, &other.flags)
    }
}

/// Stock delay before keyboard navigation and acceptance.
pub const DEFAULT_INTERACTION_DELAY: Duration = Duration::from_millis(75);

#[derive(Clone, Copy, Debug)]
pub struct CompletionConfig {
    pub activate_on_typing: bool,
    /// Delay for typing and refreshes of published results, even when explicit.
    /// An explicit start or composition restart overrides this delay until a
    /// query batch starts from the shared timer. An invalidated late result
    /// retries immediately.
    pub typing_delay: Duration,
    pub update_sync_time: Duration,
    pub interaction_delay: Duration,
    /// Select the first option by default. When the list is rebuilt, keep a
    /// selection from a non-default row only if the new list contains the
    /// same item from the shared [`SourceResult::options`] allocation.
    pub select_on_open: bool,
    pub match_mode: MatchMode,
}

impl Default for CompletionConfig {
    fn default() -> Self {
        Self {
            activate_on_typing: true,
            typing_delay: Duration::from_millis(100),
            update_sync_time: Duration::from_millis(100),
            interaction_delay: DEFAULT_INTERACTION_DELAY,
            select_on_open: true,
            match_mode: MatchMode::Fuzzy,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompletionStatus {
    Inactive,
    Pending,
    Active,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompletionStep {
    Option,
    /// The number of options visible in the host's list. Pass zero when the
    /// host has no rendered list to measure. In that case, move by one option.
    Page(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompletionOptionId {
    source: SourceId,
    serial: u64,
    revision: u64,
    index: usize,
}

impl CompletionOptionId {
    pub fn source(self) -> SourceId {
        self.source
    }
}

pub struct SessionOption<'a> {
    pub id: CompletionOptionId,
    pub item: &'a CompletionItem,
    pub range: Range<usize>,
    /// Byte ranges in the display label, or in the label if there is no display label.
    pub match_ranges: Vec<Range<usize>>,
    pub score: i64,
}

#[derive(Clone)]
struct Patch {
    before: usize,
    backward_head: usize,
    state: EditorState,
    changes: ChangeDesc,
    kind: Interaction,
    touches_pending_cursor: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Interaction {
    Typing,
    Backward,
    Other,
    Reset,
}

impl Interaction {
    fn simple(self) -> bool {
        matches!(self, Self::Typing | Self::Backward)
    }
}

struct Active {
    result: Arc<SourceResult>,
    range: Range<usize>,
    // The byte coordinate for the editor cutoff may be inside a supplementary
    // scalar. Map and compare it as a position, but never use it to slice text.
    limit: usize,
    explicit: bool,
    serial: u64,
    revision: u64,
}

impl Active {
    fn new(query: &CompletionQuery, result: SourceResult) -> Result<Self, EditError> {
        let range = result_range(&result, query.state())?;
        let mut limit = query.position.min(range.start);
        if !query.explicit && limit < query.position {
            let prefix = &query.state().text().as_str()[limit..query.position];
            limit += EditorOffsets::new(prefix).source(1);
        }
        Ok(Self {
            result: Arc::new(result),
            range,
            limit,
            explicit: query.explicit,
            serial: query.serial,
            revision: 0,
        })
    }

    fn update(mut self, patch: &Patch, activate: bool) -> Phase {
        let retry = || {
            if activate {
                Phase::Pending(false)
            } else {
                Phase::Idle
            }
        };
        if patch.kind == Interaction::Reset
            || patch.kind == Interaction::Other
                && patch.changes.touches_range(self.range.clone()) != RangeTouch::None
        {
            return retry();
        }
        if !patch.changes.is_empty()
            && let Some(map) = &self.result.map
        {
            let Some(mapped) = map(&self.result, &patch.changes) else {
                return retry();
            };
            self.set_result(mapped);
        }
        let Some(start) = patch
            .changes
            .map_pos(self.range.start, Assoc::Before, MapMode::Simple)
        else {
            return retry();
        };
        let Some(end) = patch
            .changes
            .map_pos(self.range.end, Assoc::After, MapMode::Simple)
        else {
            return retry();
        };
        let head = cursor(&patch.state);
        if patch.state.text().slice(start..end).is_none()
            || patch.kind.simple()
                && (head > end
                    || patch.kind == Interaction::Backward
                        && (patch.before == self.range.start || patch.backward_head < self.limit))
        {
            return retry();
        }
        self.range = start..end;
        self.limit = patch
            .changes
            .map_pos(self.limit, Assoc::Before, MapMode::Simple)
            .unwrap_or(start);
        if !patch.kind.simple() || self.result.valid_in(&patch.state, self.range.clone()) {
            return Phase::Active(self);
        }
        if let Some(update) = &self.result.update
            && let Some(result) = update(&self.result, self.range.clone(), &patch.state)
            && let Ok(range) = result_range(&result, &patch.state)
        {
            self.set_result(result);
            self.range = range;
            return Phase::Active(self);
        }
        Phase::Pending(self.explicit)
    }

    fn set_result(&mut self, result: SourceResult) {
        if !Arc::ptr_eq(&self.result.options, &result.options) {
            self.revision = self.revision.wrapping_add(1);
        }
        self.result = Arc::new(result);
    }
}

fn result_range(result: &SourceResult, state: &EditorState) -> Result<Range<usize>, EditError> {
    let range = result.from..result.to.unwrap_or_else(|| cursor(state));
    state
        .text()
        .slice(range.clone())
        .ok_or(EditError::InvalidRange)?;
    Ok(range)
}

enum QueryUpdate {
    Published,
    Edit(Patch),
    Start(bool),
    Close,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Composition {
    None,
    Started,
    Typed,
    MovedAfterTyping,
}

struct Running {
    query: CompletionQuery,
    started: Duration,
    updates: Vec<QueryUpdate>,
    finished: Option<Option<Active>>,
    // Some(explicit) while completion is pending; None after dismissal.
    requested: Option<bool>,
}

impl Running {
    fn past_update_limit(&self, now: Duration) -> bool {
        self.updates.len() >= MAX_UPDATES && now.saturating_sub(self.started) > MIN_ABORT_TIME
    }
}

enum Phase {
    Idle,
    Pending(bool),
    Retry { explicit: bool, due: Duration },
    Running(Box<Running>),
    Active(Active),
}

impl Phase {
    fn pending(&self) -> bool {
        match self {
            Self::Pending(_) | Self::Retry { .. } => true,
            Self::Running(running) => running.requested.is_some(),
            Self::Idle | Self::Active(_) => false,
        }
    }

    fn cancel(&self) {
        if let Self::Running(running) = self {
            running.query.cancel();
        }
    }
}

struct Source {
    id: SourceId,
    phase: Phase,
}

struct DisplayedOption {
    id: CompletionOptionId,
    items: Arc<[CompletionItem]>,
    match_ranges: Vec<Range<usize>>,
    score: i64,
}

struct Popup {
    anchor: usize,
    shown_at: Duration,
    disabled: bool,
    options: Vec<DisplayedOption>,
    selected: Option<CompletionOptionId>,
    render_range: Range<usize>,
}

/// Read-only render data, including retained rows during a pending refresh.
/// The anchor is a UTF-8 byte position in the current snapshot.
pub struct CompletionPopup<'a> {
    pub anchor: usize,
    pub disabled: bool,
    pub rows: Vec<CompletionRow<'a>>,
}

/// A displayed option, which can outlive its source's active result.
pub struct CompletionRow<'a> {
    pub id: CompletionOptionId,
    pub item: &'a CompletionItem,
    pub selected: bool,
    /// Byte ranges in the displayed label.
    pub match_ranges: &'a [Range<usize>],
}

/// Coordinates with caller-owned timers and async providers. All durations must
/// come from the same monotonic clock. A host must forward accepted editor
/// updates before asking the session to produce new completion transactions.
pub struct CompletionSession {
    config: CompletionConfig,
    activate_on_completion: Option<Box<ActivateOnCompletion>>,
    compare_completions: Option<Box<CompareCompletions>>,
    state: EditorState,
    sources: Vec<Source>,
    next_serial: u64,
    // The shared start-command delay, separate from each provider's explicit flag.
    start_queued: bool,
    query_due: Option<Duration>,
    publication: PublicationTimers<Duration>,
    popup: Option<Popup>,
    max_rendered_options: NonZeroUsize,
    composition: Composition,
    composition_restarts: VecDeque<Duration>,
}

impl CompletionSession {
    pub fn new(
        state: &EditorState,
        config: CompletionConfig,
        sources: impl IntoIterator<Item = SourceId>,
    ) -> Self {
        let mut session = Self {
            config,
            activate_on_completion: None,
            compare_completions: None,
            state: state.clone(),
            sources: Vec::new(),
            next_serial: 0,
            start_queued: false,
            query_due: None,
            publication: PublicationTimers::new(),
            popup: None,
            max_rendered_options: NonZeroUsize::new(100).unwrap(),
            composition: Composition::None,
            composition_restarts: VecDeque::new(),
        };
        session.set_sources(sources, Duration::ZERO);
        session
    }

    /// Reactivate completion after picks accepted by `update_after_apply` for
    /// which `activate` returns true. This does not depend on typing activation.
    pub fn with_activate_on_completion(
        mut self,
        activate: impl Fn(&CompletionItem) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.activate_on_completion = Some(Box::new(activate));
        self
    }

    /// Set the order of options with equal scores, before adjacent duplicate
    /// removal. Return `Equal` to retain source order. Set this before starting
    /// a session.
    pub fn with_compare_completions(
        mut self,
        compare: impl Fn(&CompletionItem, &CompletionItem) -> SortOrder + Send + Sync + 'static,
    ) -> Self {
        self.compare_completions = Some(Box::new(compare));
        self
    }

    /// Set the maximum number of options in [`Self::popup_render_plan`]. The
    /// default is 100. A change resets the render window around the current
    /// selection. This does not limit ranking or keyboard selection.
    pub fn with_max_rendered_options(mut self, max: NonZeroUsize) -> Self {
        if max != self.max_rendered_options {
            self.max_rendered_options = max;
            if let Some(popup) = &mut self.popup {
                popup.render_range =
                    window_around(popup.options.len(), popup.selected_index(), max);
            }
        }
        self
    }

    /// Replace the language's available sources. Retain entries with unchanged IDs.
    /// Passing the same ordered IDs (after removing duplicates) leaves timers unchanged.
    pub fn set_sources(&mut self, sources: impl IntoIterator<Item = SourceId>, now: Duration) {
        let mut seen = HashSet::new();
        let sources: Vec<_> = sources.into_iter().filter(|id| seen.insert(*id)).collect();
        if self
            .sources
            .iter()
            .map(|source| source.id)
            .eq(sources.iter().copied())
        {
            return;
        }
        let active = self.status() != CompletionStatus::Inactive;
        let previous_results = self.active_sources().collect::<Vec<_>>();
        let mut old: HashMap<_, _> = self
            .sources
            .drain(..)
            .map(|source| (source.id, source.phase))
            .collect();
        self.sources = sources
            .into_iter()
            .map(|id| Source {
                id,
                phase: old.remove(&id).unwrap_or(if active {
                    Phase::Pending(false)
                } else {
                    Phase::Idle
                }),
            })
            .collect();
        for remaining in old.values() {
            remaining.cancel();
        }
        self.schedule(now);
        self.update_popup(now, !self.active_sources().eq(previous_results));
    }

    fn active_sources(&self) -> impl Iterator<Item = SourceId> + '_ {
        self.sources.iter().filter_map(|source| match source.phase {
            Phase::Active(_) => Some(source.id),
            _ => None,
        })
    }

    fn is_pending(&self) -> bool {
        self.sources.iter().any(|item| item.phase.pending())
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    pub fn status(&self) -> CompletionStatus {
        if self.is_pending() {
            CompletionStatus::Pending
        } else if self.popup.is_some() {
            CompletionStatus::Active
        } else {
            CompletionStatus::Inactive
        }
    }

    /// Start afresh. An explicit start uses a 50 ms delay for the first query batch.
    pub fn start(&mut self, explicit: bool, now: Duration) {
        self.close();
        self.start_queued = explicit;
        for source in &mut self.sources {
            source.phase = Phase::Pending(explicit);
        }
        self.schedule(now);
    }

    /// Request explicit completion if the session has a registered source.
    /// Unlike `start`, this lets an in-flight query finish unless it has
    /// exceeded the update limit. The superseded result is not shown. When
    /// processed, a reply with a result queues an explicit query without the
    /// typing delay. A reply without a result waits for a later update.
    pub fn start_completion(&mut self, now: Duration) -> bool {
        self.request_start(true, now)
    }

    /// Begin tracking input-method composition. Continue forwarding accepted
    /// edits and selection updates through [`Self::update`] or
    /// [`Self::update_after_apply`]. Ordinary completion rules still apply
    /// during composition.
    pub fn composition_start(&mut self) {
        self.composition = Composition::Started;
    }

    /// End input-method composition. If an update set the selection separately
    /// after the last typing update, queue an implicit start after 20 ms, even
    /// if typing activation is off. Drive this timer and the subsequent 50 ms
    /// query delay with [`Self::deadline`] and [`Self::take_queries`]. An
    /// in-flight provider can settle first, as with [`Self::start_completion`].
    pub fn composition_end(&mut self, now: Duration) {
        if self.composition == Composition::MovedAfterTyping {
            self.composition_restarts
                .push_back(now.saturating_add(COMPOSITION_END_DELAY));
        }
        self.composition = Composition::None;
    }

    fn request_start(&mut self, explicit: bool, now: Duration) -> bool {
        if self.sources.is_empty() {
            return false;
        }
        self.start_queued = true;
        for source in &mut self.sources {
            if let Phase::Running(running) = &mut source.phase
                && !running.past_update_limit(now)
            {
                running.updates.push(QueryUpdate::Start(explicit));
                running.requested = Some(explicit);
            } else {
                source.phase.cancel();
                source.phase = Phase::Pending(explicit);
            }
        }
        self.schedule(now);
        self.update_popup(now, true);
        true
    }

    /// Dismiss completion and unschedule new requests. A running query keeps
    /// its provider busy until it replies or a later update cancels it. Its
    /// result cannot reopen the list. If a start timer had not fired, the next
    /// scheduled batch still uses its 50 ms delay. This does not cancel a
    /// deferred composition restart. Return whether the command was handled.
    pub fn close_completion(&mut self) -> bool {
        self.close_completion_at(Duration::ZERO)
    }

    /// Dismiss at a known host time. The close transaction counts toward the
    /// update limit: it aborts a busy provider on its 51st or later update
    /// only when the query is more than one second old.
    pub fn close_completion_at(&mut self, now: Duration) -> bool {
        if self.status() == CompletionStatus::Inactive {
            return false;
        }
        for source in &mut self.sources {
            if let Phase::Running(running) = &mut source.phase
                && !running.past_update_limit(now)
            {
                running.updates.push(QueryUpdate::Close);
                running.requested = None;
            } else {
                source.phase.cancel();
                source.phase = Phase::Idle;
            }
        }
        self.query_due = None;
        self.popup = None;
        true
    }

    /// Dismiss completion, reset its timers and composition tracking, and
    /// immediately cancel all running requests.
    pub fn close(&mut self) {
        for source in &mut self.sources {
            source.phase.cancel();
            source.phase = Phase::Idle;
        }
        self.start_queued = false;
        self.query_due = None;
        self.publication = PublicationTimers::new();
        self.popup = None;
        self.composition = Composition::None;
        self.composition_restarts.clear();
    }

    /// Replay a committed edit. `changes` describes the actual accepted edit,
    /// not an unfiltered proposal. A selection set by typing or deleting is not
    /// treated as a separate caret motion. Typing and backward-delete events
    /// can update completion without changing the text or setting a selection.
    /// A backward delete compares the new caret with the old result's cutoff
    /// in editor coordinates (UTF-16), even when another caret edits the prefix.
    /// Other document edits cancel running queries. With no explicit selection,
    /// a pending provider can still retry if the edit does not touch the new
    /// selection start in editor coordinates.
    pub fn update(
        &mut self,
        state: &EditorState,
        changes: &ChangeDesc,
        selection_set: bool,
        user_event: Option<&str>,
        now: Duration,
    ) -> Result<(), EditError> {
        self.record_update(state, changes, selection_set, user_event, None, now)
            .map(|_| ())
    }

    /// Forward a successfully applied transaction, including its pick annotation
    /// and selection effects from [`set_selected_completion_effect`]. Pass the
    /// final proposal (after host planning) and the resolved transaction (after
    /// editor filters). For example, capture `resolved` in the check of
    /// `EditorView::update_checked`, then call this only after it succeeds.
    /// A filtered pick does not activate completion. Filters must preserve the
    /// pick, event, changes, selection, and proposed effects. Only the resolved
    /// selection effects are applied. Do not forward rejected transactions.
    /// Return whether the pick asked the session to reactivate.
    pub fn update_after_apply(
        &mut self,
        state: &EditorState,
        proposed: &Transaction,
        resolved: &Transaction,
        now: Duration,
    ) -> Result<bool, EditError> {
        let proposal = proposed.annotation(picked_completion());
        let picked = proposal.filter(|item| {
            resolved.annotation(picked_completion()) == Some(*item)
                && proposed.user_event() == resolved.user_event()
                && proposed.changes() == resolved.changes()
                && proposed.selection() == resolved.selection()
                && resolved.effects().len() >= proposed.effects().len()
                && proposed
                    .effects()
                    .iter()
                    .zip(resolved.effects())
                    .all(|(a, b)| a.same_value(b))
        });
        let event = if proposal.is_some() && picked.is_none() {
            None
        } else {
            resolved.user_event()
        };
        let mut changes = resolved.changes().clone();
        changes.remove_noops(self.state.text());
        let (reactivate, rebuilt) = self.record_update(
            state,
            &changes.desc(self.state.text().len())?,
            resolved.selection().is_some(),
            event,
            picked,
            now,
        )?;
        // Render only the final valid choice, not each intermediate effect.
        if let Some(popup) = &mut self.popup
            && let Some(index) = resolved
                .effects()
                .iter()
                .filter_map(|effect| effect.get(&SET_SELECTED).copied())
                .rfind(|index| index.is_none_or(|index| index < popup.options.len()))
            && popup.select(index, self.max_rendered_options)
        {
            if rebuilt {
                // A fresh list starts its window at the final choice, even if cleared.
                popup.render_range =
                    window_around(popup.options.len(), index, self.max_rendered_options);
            }
            self.schedule(now);
        }
        Ok(reactivate)
    }

    // Return whether the pick requested activation and whether the popup was rebuilt.
    fn record_update(
        &mut self,
        state: &EditorState,
        changes: &ChangeDesc,
        selection_set: bool,
        user_event: Option<&str>,
        picked: Option<&CompletionItem>,
        now: Duration,
    ) -> Result<(bool, bool), EditError> {
        if changes.length() != self.state.text().len() || changes.new_length() != state.text().len()
        {
            return Err(EditError::MismatchedLength);
        }
        let matches_event = |expected| {
            user_event.is_some_and(|name: &str| {
                name == expected
                    || name
                        .strip_prefix(expected)
                        .is_some_and(|tail| tail.starts_with('.'))
            })
        };
        let mut reactivate = false;
        if matches_event("input.complete")
            && let Some(item) = picked
        {
            let configured = ACTIVATION.read(state)?;
            reactivate = self
                .activate_on_completion
                .as_deref()
                .or(configured.as_deref())
                .is_some_and(|activate| activate(item));
        }
        let kind = if reactivate {
            Interaction::Reset
        } else if matches_event("input.type") {
            Interaction::Typing
        } else if matches_event("delete.backward") {
            Interaction::Backward
        } else if selection_set {
            Interaction::Reset
        } else {
            Interaction::Other
        };
        let activate = reactivate || kind == Interaction::Typing && self.config.activate_on_typing;
        if !reactivate && changes.is_empty() && !selection_set {
            // Only forward an event-only update to running providers and timers
            // if it changes completion state or revalidates an active result.
            let affects_completion = self.sources.iter().any(|source| match &source.phase {
                Phase::Idle => activate,
                Phase::Running(running) => activate && running.requested.is_none(),
                Phase::Active(_) => kind.simple(),
                Phase::Pending(_) | Phase::Retry { .. } => false,
            });
            if !affects_completion {
                self.state = state.clone();
                return Ok((false, false));
            }
        }
        let pending_edit = kind == Interaction::Other && self.is_pending();
        let backward = kind == Interaction::Backward
            && self
                .sources
                .iter()
                .any(|source| matches!(source.phase, Phase::Active(_) | Phase::Running(_)));
        let head = cursor(state);
        let head_at_old_offset = if (pending_edit || backward) && !changes.is_empty() {
            // Compare coordinates across snapshots without mapping through the edit.
            let position = EditorOffsets::new(&state.text().as_str()[..head]).editor(head);
            EditorOffsets::new(self.state.text().as_str()).source(position)
        } else {
            head
        };
        let touches_pending_cursor = pending_edit
            && changes.touches_range(head_at_old_offset..head_at_old_offset) != RangeTouch::None;
        let patch = Patch {
            before: cursor(&self.state),
            backward_head: head_at_old_offset,
            state: state.clone(),
            changes: changes.clone(),
            kind,
            touches_pending_cursor,
        };
        if let Some(popup) = &mut self.popup {
            popup.anchor = changes
                .map_pos(popup.anchor, Assoc::Before, MapMode::Simple)
                .expect("the popup anchor is in the old snapshot");
        }
        let mut rebuild = selection_set;
        for source in &mut self.sources {
            let old = std::mem::replace(&mut source.phase, Phase::Idle);
            source.phase = match old {
                Phase::Active(active) => {
                    let result = Arc::clone(&active.result);
                    let phase = active.update(&patch, activate);
                    rebuild |= match &phase {
                        Phase::Active(next) => {
                            !Arc::ptr_eq(&result, &next.result)
                                || changes.touches_range(next.range.clone()) != RangeTouch::None
                        }
                        _ => true,
                    };
                    phase
                }
                Phase::Running(mut running) => {
                    if activate && running.requested.is_none() {
                        running.requested = Some(false);
                    }
                    let reset = kind == Interaction::Reset
                        || !changes.is_empty()
                            && (!kind.simple() || running.query.wants_abort_on_change())
                        || running.past_update_limit(now);
                    if reset {
                        running.query.cancel();
                        pending_after_reset(
                            running.requested.map_or(Phase::Idle, Phase::Pending),
                            &patch,
                            activate,
                        )
                    } else {
                        running.updates.push(QueryUpdate::Edit(patch.clone()));
                        Phase::Running(running)
                    }
                }
                pending @ (Phase::Pending(_) | Phase::Retry { .. }) => {
                    pending_after_reset(pending, &patch, activate)
                }
                Phase::Idle if activate => Phase::Pending(false),
                Phase::Idle => Phase::Idle,
            };
        }
        self.state = state.clone();
        self.schedule(now);
        let rebuilt = self.update_popup(now, rebuild);
        if self.composition != Composition::None {
            if kind == Interaction::Typing {
                self.composition = Composition::Typed;
            } else if self.composition == Composition::Typed && selection_set {
                self.composition = Composition::MovedAfterTyping;
            }
        }
        Ok((reactivate, rebuilt))
    }

    /// The next timer deadline for queries, publication, or composition recovery.
    pub fn deadline(&self) -> Option<Duration> {
        self.query_due
            .into_iter()
            .chain(self.publication.next())
            .chain(self.composition_restarts.front().copied())
            .chain(self.sources.iter().filter_map(|source| match source.phase {
                Phase::Retry { due, .. } => Some(due),
                _ => None,
            }))
            .min()
    }

    /// Publish any ready results and start queries whose deadlines have elapsed.
    /// If intervening edits or commands invalidate a late result, retry with
    /// the pending request's explicit flag without waiting for the typing delay.
    /// A late empty reply can leave the source pending without a new timer.
    /// An editor update or publication can restart the shared query delay,
    /// including a publication that refreshes a disabled popup.
    pub fn take_queries(&mut self, now: Duration) -> Vec<CompletionQuery> {
        while let Some(due) = self.publication.next().filter(|&due| now >= due) {
            self.publication.fire(due);
            self.publish(now);
        }
        while self
            .composition_restarts
            .front()
            .is_some_and(|&due| now >= due)
        {
            self.composition_restarts.pop_front();
            self.request_start(false, now);
        }
        let debounce_elapsed = self.query_due.is_some_and(|due| now >= due);
        if debounce_elapsed {
            self.start_queued = false;
            self.query_due = None;
        }
        let mut ready = Vec::new();
        for source in &mut self.sources {
            let explicit = match source.phase {
                Phase::Pending(explicit) if debounce_elapsed => explicit,
                Phase::Retry { explicit, due } if now >= due => explicit,
                _ => continue,
            };
            let query = CompletionQuery {
                source: source.id,
                serial: self.next_serial,
                state: self.state.clone(),
                position: cursor(&self.state),
                explicit,
                flags: Arc::new(AtomicU8::new(0)),
            };
            self.next_serial = self.next_serial.wrapping_add(1);
            source.phase = Phase::Running(Box::new(Running {
                query: query.clone(),
                started: now,
                updates: Vec::new(),
                finished: None,
                requested: Some(explicit),
            }));
            ready.push(query);
        }
        // After a debounced refresh starts, give it one sync interval to
        // finish before showing results from any providers that survived.
        if debounce_elapsed && !ready.is_empty() && self.popup_disabled() {
            self.publication
                .arm(now.saturating_add(self.config.update_sync_time));
        }
        ready
    }

    /// Resolve a source. Return `false` for a request that is obsolete, foreign,
    /// or already finished. A query still running after `close_completion`
    /// can complete, but its result is discarded. Pass `None` for no candidates.
    pub fn finish_query(
        &mut self,
        query: &CompletionQuery,
        result: Option<SourceResult>,
        now: Duration,
    ) -> Result<bool, EditError> {
        let Some(current) = self.sources.iter_mut().find(|item| item.id == query.source) else {
            return Ok(false);
        };
        let Phase::Running(running) = &mut current.phase else {
            return Ok(false);
        };
        if !running.query.matches(query) || running.finished.is_some() || query.is_cancelled() {
            return Ok(false);
        }
        let validation = result.map(|result| Active::new(query, result)).transpose();
        let error = match validation {
            Ok(result) => {
                running.finished = Some(result);
                None
            }
            Err(error) => {
                running.finished = Some(None);
                Some(error)
            }
        };
        if !self.sources.iter().any(
            |source| matches!(&source.phase, Phase::Running(running) if running.finished.is_none()),
        ) {
            self.publish(now);
        } else if !self.publication.armed() {
            self.publication
                .arm(now.saturating_add(self.config.update_sync_time));
        }
        error.map_or(Ok(true), Err)
    }

    /// Close active completion after a provider error. Ignore obsolete errors.
    pub fn fail_query(&mut self, query: &CompletionQuery) -> bool {
        let active = self.sources.iter().any(|source| {
            matches!(&source.phase, Phase::Running(running) if running.finished.is_none() && running.query.matches(query))
        });
        if active {
            self.close();
        }
        active
    }

    fn publish(&mut self, now: Duration) {
        self.publication.cancel_current();
        let mut published = false;
        for source in &mut self.sources {
            let Phase::Running(running) = &mut source.phase else {
                continue;
            };
            let Some(result) = running.finished.take() else {
                continue;
            };
            let mut phase = result.map_or(Phase::Idle, Phase::Active);
            let returned = matches!(phase, Phase::Active(_));
            for update in &running.updates {
                let patch = match update {
                    QueryUpdate::Published => continue,
                    QueryUpdate::Edit(patch) => patch,
                    QueryUpdate::Start(explicit) => {
                        phase = Phase::Pending(*explicit);
                        continue;
                    }
                    QueryUpdate::Close => {
                        phase = Phase::Idle;
                        continue;
                    }
                };
                let activate = patch.kind == Interaction::Typing && self.config.activate_on_typing;
                phase = match phase {
                    Phase::Active(result) => result.update(patch, activate),
                    Phase::Pending(_) => pending_after_reset(phase, patch, activate),
                    _ if activate => Phase::Pending(false),
                    _ => Phase::Idle,
                };
            }
            source.phase = match running.requested {
                Some(explicit) if returned && !matches!(phase, Phase::Active(_)) => {
                    // Retry this provider without changing the other providers' timer.
                    Phase::Retry { explicit, due: now }
                }
                Some(explicit) if matches!(phase, Phase::Pending(_)) => {
                    // An empty reply cannot clear an activation restored by typing or a command.
                    Phase::Pending(explicit)
                }
                Some(_) => {
                    published = true;
                    phase
                }
                None => Phase::Idle,
            };
        }
        if published || self.popup_disabled() {
            self.rebuild_popup(now, self.is_pending());
            for source in &mut self.sources {
                if let Phase::Running(running) = &mut source.phase {
                    if running.past_update_limit(now) {
                        running.query.cancel();
                        source.phase = running.requested.map_or(Phase::Idle, Phase::Pending);
                    } else {
                        running.updates.push(QueryUpdate::Published);
                    }
                }
            }
            // Upstream publishes through a state update, which re-arms the
            // shared debounce. Immediate retries use separate deadlines.
            if self
                .sources
                .iter()
                .any(|source| matches!(source.phase, Phase::Pending(_)))
            {
                self.schedule(now);
            }
        }
    }

    fn schedule(&mut self, now: Duration) {
        if self
            .sources
            .iter()
            .any(|item| matches!(item.phase, Phase::Pending(_)))
        {
            let delay = if self.start_queued {
                START_DELAY
            } else {
                self.config.typing_delay
            };
            self.query_due = Some(now.saturating_add(delay));
        } else {
            // Cancel the timer without consuming its explicit-start delay.
            self.query_due = None;
        }
        // Keep the shared publication timer across a reset. It can also
        // publish a replacement batch that settles before its deadline.
    }

    fn popup_disabled(&self) -> bool {
        self.popup.as_ref().is_some_and(|popup| popup.disabled)
    }

    fn update_popup(&mut self, now: Duration, rebuild: bool) -> bool {
        let pending = self.is_pending();
        if rebuild {
            if pending && let Some(popup) = &mut self.popup {
                popup.disabled = true;
            } else {
                self.rebuild_popup(now, pending);
                return true;
            }
        } else if !pending && self.popup_disabled() {
            self.clear_popup();
        }
        false
    }

    fn rebuild_popup(&mut self, now: Duration, pending: bool) {
        let options = self.rank_options().unwrap_or_default();
        if !options.is_empty() {
            let kept = self.popup.as_ref().and_then(|popup| {
                let selected = popup.selected?;
                if self.config.select_on_open && selected == popup.options[0].id {
                    return None;
                }
                let previous = popup.options.iter().find(|row| row.id == selected)?;
                // A fresh reply gets new row IDs even if it reuses the items.
                options.iter().position(|row| {
                    row.id.index == previous.id.index && Arc::ptr_eq(&row.items, &previous.items)
                })
            });
            let selected = kept.or(self.config.select_on_open.then_some(0));
            let anchor = self
                .sources
                .iter()
                .filter_map(|source| match &source.phase {
                    Phase::Active(active) => Some(active.range.start),
                    _ => None,
                })
                .min()
                .expect("ranked options have an active source");
            self.popup = Some(Popup {
                anchor,
                shown_at: self.popup.as_ref().map_or(now, |popup| popup.shown_at),
                disabled: false,
                selected: selected.map(|index| options[index].id),
                render_range: window_around(options.len(), selected, self.max_rendered_options),
                options,
            });
        } else if let Some(popup) = self.popup.as_mut().filter(|_| pending) {
            popup.disabled = true;
        } else if !pending {
            self.clear_popup();
        }
    }

    fn clear_popup(&mut self) {
        self.popup = None;
        for source in &mut self.sources {
            if matches!(source.phase, Phase::Active(_)) {
                source.phase = Phase::Idle;
            }
        }
    }

    fn rank_options(&self) -> Result<Vec<DisplayedOption>, EditError> {
        let configured = COMPARISON.read(&self.state)?;
        let compare = self
            .compare_completions
            .as_deref()
            .or(configured.as_deref());
        let active: Vec<_> = self
            .sources
            .iter()
            .filter_map(|source| match &source.phase {
                Phase::Active(active) => Some((source.id, active)),
                _ => None,
            })
            .collect();
        let borrowed: Vec<Vec<_>> = active
            .iter()
            .map(|(_, item)| {
                item.result
                    .options
                    .iter()
                    .map(CompletionItem::as_completion)
                    .collect()
            })
            .collect();
        let mut owners = HashMap::new();
        let results: Vec<_> = active
            .iter()
            .zip(&borrowed)
            .map(|((source, active), list)| {
                for (index, completion) in list.iter().enumerate() {
                    let id = CompletionOptionId {
                        source: *source,
                        serial: active.serial,
                        revision: active.revision,
                        index,
                    };
                    owners.insert(
                        std::ptr::from_ref(completion),
                        (id, &active.result.options[index], &active.result),
                    );
                }
                CompletionResult {
                    range: active.range.clone(),
                    options: list,
                    filter: active.result.filter,
                }
            })
            .collect();
        let ranked = rank(
            |range| self.state.slice_doc(range),
            &results,
            self.config.match_mode,
            |a, b| {
                if let Some(compare) = compare {
                    compare(
                        owners[&std::ptr::from_ref(a)].1,
                        owners[&std::ptr::from_ref(b)].1,
                    )
                } else {
                    compare_completions(a, b)
                }
            },
            |completion, matched| {
                let (_, item, result) = owners[&std::ptr::from_ref(completion)];
                result
                    .match_ranges
                    .as_ref()
                    .map_or_else(Vec::new, |hook| hook(item, matched))
            },
        )?;
        Ok(ranked
            .into_iter()
            .map(|row| {
                let (id, _, result) = owners[&std::ptr::from_ref(row.completion)];
                DisplayedOption {
                    id,
                    items: Arc::clone(&result.options),
                    match_ranges: row.match_ranges,
                    score: row.score,
                }
            })
            .collect())
    }

    fn enabled_popup(&self) -> Option<&Popup> {
        self.popup.as_ref().filter(|popup| !popup.disabled)
    }

    fn active_result(&self, id: SourceId) -> Option<&Active> {
        self.sources.iter().find_map(|source| match &source.phase {
            Phase::Active(active) if source.id == id => Some(active),
            _ => None,
        })
    }

    fn resolve_option<'a>(&'a self, option: &'a DisplayedOption) -> Option<SessionOption<'a>> {
        let active = self.active_result(option.id.source)?;
        Some(SessionOption {
            id: option.id,
            item: &option.items[option.id.index],
            range: active.range.clone(),
            match_ranges: option.match_ranges.clone(),
            score: option.score,
        })
    }

    /// Read all popup rows, including stale rows while a refresh disables
    /// keyboard input. Use [`Self::popup_render_plan`] for the bounded render
    /// window. A stale row may no longer have a writable replacement range.
    /// Check the result from [`Self::accept_pointer`] before applying a pick.
    pub fn popup(&self) -> Option<CompletionPopup<'_>> {
        let popup = self.popup.as_ref()?;
        Some(CompletionPopup {
            anchor: popup.anchor,
            disabled: popup.disabled,
            rows: popup
                .options
                .iter()
                .map(|row| row.as_row(popup.selected))
                .collect(),
        })
    }

    /// Plan the rows, headers, and continuations to draw. The window stays
    /// in place while the selection stays inside it or is cleared. If the
    /// selection leaves the window or the list is rebuilt, recalculate it.
    pub fn popup_render_plan(&self) -> Option<CompletionRenderPlan<'_>> {
        self.popup.as_ref().map(Popup::render_plan)
    }

    /// Read the ranked options. Matching uses [`EditorState::slice_doc`], so
    /// the query text uses the state's line separator. A popup disabled by a
    /// pending refresh has no available options until it is rebuilt.
    pub fn options(&self) -> Result<Vec<SessionOption<'_>>, EditError> {
        Ok(self
            .enabled_popup()
            .into_iter()
            .flat_map(|popup| &popup.options)
            .filter_map(|option| self.resolve_option(option))
            .collect())
    }

    /// Read the selected ID only when the popup is enabled.
    pub fn selected(&self) -> Option<CompletionOptionId> {
        self.enabled_popup()?.selected
    }

    /// Read the selected option, even in a read-only editor.
    pub fn selected_completion(&self) -> Result<Option<SessionOption<'_>>, EditError> {
        Ok(self.selected().and_then(|id| self.displayed_option(id)))
    }

    /// Read the selected index in the current ranked list.
    pub fn selected_completion_index(&self) -> Result<Option<usize>, EditError> {
        Ok(self.enabled_popup().and_then(Popup::selected_index))
    }

    /// Select an index in the displayed list without waiting for the keyboard
    /// interaction delay. A disabled list keeps the selection but does not
    /// expose it. Pass `None` to clear it. Return false if there is no change
    /// or the index is out of range. Use [`set_selected_completion_effect`]
    /// to select a row as part of an editor transaction.
    pub fn set_selected_completion(&mut self, index: Option<usize>) -> Result<bool, EditError> {
        let Some(popup) = &mut self.popup else {
            return Ok(false);
        };
        Ok(popup.select(index, self.max_rendered_options))
    }

    /// Move the selection after the minimum interaction delay. Option motion
    /// wraps around, and page motion stops at the first or last option.
    pub fn move_selection(
        &mut self,
        forward: bool,
        step: CompletionStep,
        now: Duration,
    ) -> Result<bool, EditError> {
        if !self.can_interact(now) {
            return Ok(false);
        }
        let popup = self.popup.as_mut().expect("interactive popup");
        let last = popup.options.len() - 1;
        let current = popup.selected_index();
        let next = match (current, forward, step) {
            (None, true, _) => 0,
            (None, false, _) => last,
            (Some(at), true, CompletionStep::Option) => {
                if at == last {
                    0
                } else {
                    at + 1
                }
            }
            (Some(at), false, CompletionStep::Option) => at.checked_sub(1).unwrap_or(last),
            (Some(at), forward, CompletionStep::Page(visible)) => {
                let amount = if visible == 0 {
                    1
                } else {
                    (visible - 1).max(2)
                };
                if forward {
                    at.saturating_add(amount).min(last)
                } else {
                    at.saturating_sub(amount)
                }
            }
        };
        popup.select(Some(next), self.max_rendered_options);
        Ok(true)
    }

    fn can_interact(&self, now: Duration) -> bool {
        self.enabled_popup().is_some_and(|popup| {
            now.saturating_sub(popup.shown_at) >= self.config.interaction_delay
        })
    }

    /// Build a text completion edit if the option remains available after the
    /// minimum interaction delay. Do not apply it to a different snapshot.
    pub fn accept(
        &self,
        id: CompletionOptionId,
        now: Duration,
    ) -> Result<Option<Transaction>, EditError> {
        self.accept_with(id, now, insert_picked_completion)
    }

    /// Build an applied result for an eligible option. The host can supply a
    /// snippet expansion or another native edit instead of a plain insertion.
    /// For a custom completion transaction, attach `picked_completion()` and
    /// set the `input.complete` user event to enable pick activation.
    pub fn accept_with<T>(
        &self,
        id: CompletionOptionId,
        now: Duration,
        apply: impl FnOnce(&EditorState, SessionOption<'_>) -> Result<T, EditError>,
    ) -> Result<Option<T>, EditError> {
        if self.state.read_only() || !self.can_interact(now) {
            return Ok(None);
        }
        self.accept_pointer_with(id, apply)
    }

    /// Build a stock text completion for a pointer pick. The row and its
    /// source must still be eligible. Pointer picks skip the keyboard delay.
    pub fn accept_pointer(&self, id: CompletionOptionId) -> Result<Option<Transaction>, EditError> {
        self.accept_pointer_with(id, insert_picked_completion)
    }

    /// Accept an option the user clicks in the displayed list. Pointer picks
    /// skip the keyboard interaction delay. If a refresh disables the list,
    /// pass the ID from the retained row. The pick uses that row's item and
    /// its source's current replacement range. The source must still have a
    /// result. As in the pinned mousedown listener, read-only is not checked.
    pub fn accept_pointer_with<T>(
        &self,
        id: CompletionOptionId,
        apply: impl FnOnce(&EditorState, SessionOption<'_>) -> Result<T, EditError>,
    ) -> Result<Option<T>, EditError> {
        self.displayed_option(id)
            .map(|option| apply(&self.state, option))
            .transpose()
    }

    pub fn accept_selected(&self, now: Duration) -> Result<Option<Transaction>, EditError> {
        match self.selected() {
            Some(id) => self.accept(id, now),
            None => Ok(None),
        }
    }

    /// Accept before the host inserts a typed commit character. The popup
    /// must be enabled. An item's character list replaces the source's list.
    pub fn commit(
        &self,
        id: CompletionOptionId,
        character: char,
    ) -> Result<Option<Transaction>, EditError> {
        self.commit_with(id, character, insert_picked_completion)
    }

    /// Like `commit`, with a host-provided edit builder for custom application.
    pub fn commit_with<T>(
        &self,
        id: CompletionOptionId,
        character: char,
        apply: impl FnOnce(&EditorState, SessionOption<'_>) -> Result<T, EditError>,
    ) -> Result<Option<T>, EditError> {
        if character.len_utf16() != 1 || self.enabled_popup().is_none() {
            return Ok(None);
        }
        let Some(option) = self.displayed_option(id) else {
            return Ok(None);
        };
        let active = self
            .active_result(id.source)
            .expect("resolved option has an active source");
        if !option
            .item
            .commit_characters
            .as_ref()
            .unwrap_or(&active.result.commit_characters)
            .contains(&character)
        {
            return Ok(None);
        }
        apply(&self.state, option).map(Some)
    }

    fn displayed_option(&self, id: CompletionOptionId) -> Option<SessionOption<'_>> {
        let row = self
            .popup
            .as_ref()?
            .options
            .iter()
            .find(|row| row.id == id)?;
        self.resolve_option(row)
    }
}

impl Drop for CompletionSession {
    fn drop(&mut self) {
        self.close();
    }
}

fn insert_picked_completion(
    state: &EditorState,
    option: SessionOption<'_>,
) -> Result<Transaction, EditError> {
    insert_completion_text(
        state,
        option.range,
        option.item.as_completion().insertion_text(),
    )
    .map(|transaction| transaction.with_annotation(picked_completion().of(option.item.clone())))
}

fn pending_after_reset(pending: Phase, patch: &Patch, activate: bool) -> Phase {
    if patch.kind == Interaction::Reset || patch.touches_pending_cursor {
        if activate {
            Phase::Pending(false)
        } else {
            Phase::Idle
        }
    } else {
        pending
    }
}

fn cursor(state: &EditorState) -> usize {
    state.selection().main().range().start
}
