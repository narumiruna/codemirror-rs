//! Native view state, viewport updates, and inline mark decorations.
//! Mark edge rules follow CodeMirror view 6.44.0. See `docs/licenses/codemirror-view.txt`.

use std::{ops::Range as ByteRange, sync::LazyLock};

mod appearance;
pub mod bidi;
mod clipboard;
pub mod cursor;
pub mod decorations;
mod drag_drop;
pub mod events;
mod exception;
mod focus;
pub mod gutters;
pub mod highlights;
pub mod input;
pub mod keymap;
mod layout;
pub mod matches;
pub mod measure;
pub mod panels;
mod parse_viewport;
mod plugins;
mod pointer_selection;
mod scroll;
mod scroll_handlers;
pub mod selection_layers;
#[doc(hidden)]
pub mod stock_paint;
mod tab_focus;
pub mod tooltips;
mod transactions;
pub mod utf16;

pub use appearance::{dark_appearance, dark_appearance_enabled};
pub use tab_focus::TabFocusMode;
pub use transactions::TransactionStep;

pub use clipboard::{
    ClipboardCopy, ClipboardLinewiseMemory, clipboard_input_filter, clipboard_output_filter,
    clipboard_paste_handler, filter_clipboard_input, filter_clipboard_output, plan_clipboard_copy,
    plan_clipboard_paste, plan_linewise_copy, plan_linewise_copy_projected, plan_linewise_paste,
    plan_linewise_paste_projected,
};
use drag_drop::TextDrag;
pub use drag_drop::{TextDrop, TextDropPayload, TextDropTarget, drag_moves_selection};
pub use exception::{ViewException, exception_sink, log_exception};
pub use focus::{focus_change_effect, focus_change_transaction};
pub use highlights::{
    ViewHighlight, highlight_active_line, highlight_active_line_for_blocks,
    highlight_trailing_whitespace, highlight_whitespace,
};
use input::InputStep;
pub use layout::ViewMeasurements;
use layout::{LayoutFlags, validate_viewport};
pub use matches::{
    MatchContext, MatchDecorator, PlaceholderProjection, SpecialChar, SpecialCharAppearance,
    SpecialCharConfig, SpecialCharRender, SpecialCharWidget, highlight_special_chars, placeholder,
    placeholder_extension, placeholder_projection, special_char_appearance,
    special_char_decorations, special_char_extension, special_char_fallback_decorations,
};
use parse_viewport::ConfiguredViewport;
pub use parse_viewport::{
    INITIAL_PARSE_UNITS, ParseIdleStep, ParseIdleWork, ParseViewportError, ViewportBinding,
    ViewportConfig, ViewportJob, ViewportOutput, ViewportWorker, viewport_worker,
};
use plugins::ConfiguredPlugins;
pub use plugins::{PluginContext, ViewHost, ViewPluginType, update_listener};
pub use pointer_selection::{
    PointerClick, PointerHit, PointerSelection, click_adds_selection_range,
};
use scroll::anchor::ScrollAnchor;
pub use scroll::anchor::{ScrollAnchorAdjustment, ScrollAnchorGeometry};
pub use scroll::{
    CURSOR_SCROLL_MARGIN, CursorScrollMargin, EndScrollPadding, FixedScroller, SCROLL_INTO_VIEW,
    SCROLL_SNAPSHOT, ScrollBlock, ScrollDelta, ScrollOffset, ScrollRect, ScrollSnapshot,
    ScrollSnapshotGeometry, ScrollStrategy, ScrollTarget, scroll_past_end,
};
pub use scroll_handlers::{
    CoveredMargins, ScrollMargins, ScrollView, covered_margins, scroll_handler, try_scroll_handler,
};

use crate::{
    Assoc, ChangeDesc, ChangeSet, EditError, EditorSelection, EditorState, History, MapMode, Range,
    RangeValue, StateEffect, StateEffectType, Text, Transaction, history::UpdateReport,
};

/// Request that the host announce this plain-text message to the user.
/// The core does not speak or render the message itself.
pub static ANNOUNCE: LazyLock<StateEffectType<String>> = LazyLock::new(StateEffectType::new);

/// A visible document interval and the parts of that interval the host draws.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Viewport {
    interval: ByteRange<usize>,
    visible: Vec<ByteRange<usize>>,
}

impl Viewport {
    pub fn new(
        text: &Text,
        interval: ByteRange<usize>,
        visible: impl IntoIterator<Item = ByteRange<usize>>,
    ) -> Result<Self, EditError> {
        Self::checked(interval, visible, |range| {
            text.is_valid_range(range.clone())
        })
    }

    fn checked(
        interval: ByteRange<usize>,
        visible: impl IntoIterator<Item = ByteRange<usize>>,
        valid: impl Fn(&ByteRange<usize>) -> bool,
    ) -> Result<Self, EditError> {
        if !valid(&interval) {
            return Err(EditError::InvalidRange);
        }
        let mut ranges = Vec::new();
        for range in visible {
            if range.start < interval.start || range.end > interval.end || !valid(&range) {
                return Err(EditError::InvalidRange);
            }
            ranges.push(range);
        }
        Ok(Self {
            interval,
            visible: normalize(ranges),
        })
    }

    /// Create an interval around a collection of visible source ranges.
    pub fn around(
        text: &Text,
        ranges: impl IntoIterator<Item = ByteRange<usize>>,
    ) -> Result<Self, EditError> {
        let ranges: Vec<_> = ranges.into_iter().collect();
        let start = ranges.iter().map(|range| range.start).min().unwrap_or(0);
        let end = ranges.iter().map(|range| range.end).max().unwrap_or(0);
        Self::new(text, start..end, ranges)
    }

    pub fn complete(text: &Text) -> Self {
        let interval = 0..text.len();
        Self {
            interval: interval.clone(),
            visible: std::iter::once(interval).collect(),
        }
    }

    pub fn interval(&self) -> ByteRange<usize> {
        self.interval.clone()
    }
    pub fn visible_ranges(&self) -> &[ByteRange<usize>] {
        &self.visible
    }

    fn map(&self, changes: &ChangeDesc) -> Self {
        self.map_with(|pos, assoc| changes.map_pos(pos, assoc, MapMode::Simple))
    }

    fn map_with(&self, map_pos: impl Fn(usize, Assoc) -> Option<usize>) -> Self {
        let map = |range: &ByteRange<usize>| {
            map_viewport_range(range, &map_pos).expect("viewport range was in the old document")
        };
        Self {
            interval: map(&self.interval),
            visible: normalize(self.visible.iter().map(map).collect()),
        }
    }

    fn moved_from(&self, previous: &Self, map_pos: impl Fn(usize, Assoc) -> Option<usize>) -> bool {
        previous.visible.len() != self.visible.len()
            || previous
                .visible
                .iter()
                .zip(&self.visible)
                .any(|(old, new)| {
                    old != new && map_viewport_range(old, &map_pos).as_ref() != Some(new)
                })
    }
}

fn map_viewport_range(
    range: &ByteRange<usize>,
    map_pos: impl Fn(usize, Assoc) -> Option<usize>,
) -> Option<ByteRange<usize>> {
    Some(map_pos(range.start, Assoc::Before)?..map_pos(range.end, Assoc::After)?)
}

fn normalize(mut ranges: Vec<ByteRange<usize>>) -> Vec<ByteRange<usize>> {
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut result: Vec<ByteRange<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(last) = result.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
        } else {
            result.push(range);
        }
    }
    result
}

/// An inline mark over a nonempty range of document text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MarkDecoration {
    class: String,
    inclusive_start: bool,
    inclusive_end: bool,
    bidi_direction: Option<bidi::Direction>,
}

impl MarkDecoration {
    pub fn new(class: impl Into<String>) -> Self {
        Self {
            class: class.into(),
            inclusive_start: false,
            inclusive_end: false,
            bidi_direction: None,
        }
    }

    pub fn with_inclusive_edges(mut self, start: bool, end: bool) -> Self {
        self.inclusive_start = start;
        self.inclusive_end = end;
        self
    }

    /// Set the direction used when this mark is in `BIDI_ISOLATED_RANGES`.
    /// `None` uses the first strong character in the isolated text.
    pub fn with_bidi_direction(mut self, direction: Option<bidi::Direction>) -> Self {
        self.bidi_direction = direction;
        self
    }

    pub fn bidi_direction(&self) -> Option<bidi::Direction> {
        self.bidi_direction
    }

    pub fn class(&self) -> &str {
        &self.class
    }

    pub fn range(self, range: ByteRange<usize>) -> Result<Range<Self>, EditError> {
        if range.is_empty() {
            return Err(EditError::InvalidRange);
        }
        Ok(Range::new(range.start, range.end, self))
    }
}

impl RangeValue for MarkDecoration {
    fn start_side(&self) -> i32 {
        if self.inclusive_start {
            -1
        } else {
            500_000_000
        }
    }
    fn end_side(&self) -> i32 {
        if self.inclusive_end { 1 } else { -600_000_000 }
    }

    fn eq(&self, other: &Self) -> bool {
        self.class == other.class && self.bidi_direction == other.bidi_direction
    }
}

/// A native editor update. Coordinates in `changes` link the two states.
pub struct ViewUpdate<'a> {
    pub start_state: &'a EditorState,
    pub state: &'a EditorState,
    pub changes: &'a ChangeDesc,
    /// Accepted effects in the final document's coordinates. Geometry reports,
    /// direct selection reports, and parser publications have none.
    pub effects: &'a [StateEffect],
    /// The original step coordinates and metadata for a headless input.
    /// Other updates leave this slice empty.
    pub input_steps: &'a [InputStep],
    /// Accepted transaction steps in dispatch order. Includes headless input.
    /// Includes history replay transactions. Direct selection, geometry,
    /// and publication reports do not carry transaction steps.
    pub transactions: &'a [TransactionStep],
    pub start_viewport: &'a Viewport,
    pub viewport: &'a Viewport,
    pub selection_set: bool,
    /// The visible ranges changed, including when an edit only moved their
    /// byte offsets. To detect a change to the enclosing interval alone,
    /// compare the intervals of `start_viewport` and `viewport`.
    pub viewport_changed: bool,
    /// Measured block heights or vertical padding changed.
    pub height_changed: bool,
    /// Host dimensions, scale, padding, or measured text metrics changed.
    /// Use [`Self::geometry_changed`] to also include height and document edits.
    pub layout_changed: bool,
    /// The host reported a focus change, or an accepted transaction marked
    /// this as a focus update. A transaction marker does not change `focused`.
    pub focus_changed: bool,
    pub focused: bool,
}

impl ViewUpdate<'_> {
    pub fn doc_changed(&self) -> bool {
        !self.changes.is_empty()
    }

    /// A document edit or an observed size change. A viewport translation
    /// alone is not a size change.
    pub fn geometry_changed(&self) -> bool {
        self.doc_changed() || self.height_changed || self.layout_changed
    }

    /// Return true if the visible ranges changed beyond mapping their offsets
    /// through the edit. A change in the number of ranges counts as movement,
    /// even when an edit caused the ranges to join.
    pub fn viewport_moved(&self) -> bool {
        self.viewport.moved_from(self.start_viewport, |pos, assoc| {
            self.changes.map_pos(pos, assoc, MapMode::Simple)
        })
    }

    /// Plain-text announcements for the host, in dispatch order.
    pub fn announcements(&self) -> impl Iterator<Item = &str> {
        self.effects
            .iter()
            .filter_map(|effect| effect.get(&ANNOUNCE).map(String::as_str))
    }
}

/// A subscriber to edits, selection updates, viewport changes, and focus changes.
pub trait ViewPlugin {
    fn update(&mut self, _update: &ViewUpdate<'_>) {}

    /// A returned error disables the plugin without undoing the accepted edit.
    /// Rust panics are not intercepted.
    fn try_update(&mut self, update: &ViewUpdate<'_>) -> Result<(), ViewException> {
        self.update(update);
        Ok(())
    }

    /// Observe an already-routed event before any handler. Check the event
    /// name before acting. An error goes to the sink without disabling the plugin.
    fn observe_host_event(
        &mut self,
        _state: &EditorState,
        _event: &events::HostEvent<'_>,
    ) -> Result<(), ViewException> {
        Ok(())
    }

    /// Handle an already-routed event. Return `Ok(true)` to stop routing and
    /// request cancellation. An error goes to the sink without disabling the plugin.
    fn handle_host_event(
        &mut self,
        _state: &EditorState,
        _event: &mut events::HostEvent<'_>,
    ) -> Result<bool, ViewException> {
        Ok(false)
    }

    fn destroy(&mut self) {}
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PluginId(usize);

/// A request to reveal a range or restore the editor's own scroll position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollRequest {
    Reveal(ScrollTarget),
    Restore(ScrollSnapshot),
}

impl ScrollRequest {
    fn map(self, changes: &ChangeDesc) -> Option<Self> {
        match self {
            Self::Reveal(target) => target.map(changes).map(Self::Reveal),
            Self::Restore(snapshot) => snapshot.map(changes).map(Self::Restore),
        }
    }

    fn clip(self, text: &Text) -> Option<Self> {
        match self {
            Self::Reveal(target) => target.clip(text).map(Self::Reveal),
            Self::Restore(snapshot) => snapshot.clip(text).map(Self::Restore),
        }
    }
}

enum Transition<'a> {
    Direct,
    Transactions {
        steps: &'a [TransactionStep],
        input: bool,
        focus_changed: bool,
    },
}

#[derive(Default)]
struct UpdateDetails<'a> {
    selection_set: bool,
    focus_changed: bool,
    effects: &'a [StateEffect],
    input_steps: &'a [InputStep],
    transactions: &'a [TransactionStep],
    layout: LayoutFlags,
}

/// Editor state and history with the lifecycle needed by a native view host.
pub struct EditorView<M> {
    history: History<M>,
    host: ViewHost,
    viewport: Viewport,
    measurements: Option<ViewMeasurements>,
    viewport_worker: ConfiguredViewport,
    scroll_request: Option<ScrollRequest>,
    scroll_anchor: ScrollAnchor,
    text_drag: TextDrag,
    tab_focus: TabFocusMode,
    focused: bool,
    revision: u64,
    next_plugin: usize,
    plugins: Vec<(PluginId, Box<dyn ViewPlugin>)>,
    configured: ConfiguredPlugins,
}

impl<M: Clone> EditorView<M> {
    pub fn new(state: EditorState) -> Self {
        Self::create(state, None, ViewHost::default())
    }

    /// Bind plugin constructors to this host across state replacement.
    pub fn new_with_host(state: EditorState, host: ViewHost) -> Self {
        Self::create(state, None, host)
    }

    /// Create a view with an initial scroll request in the given state's coordinates.
    pub fn new_with_scroll(state: EditorState, request: ScrollRequest) -> Self {
        Self::create(state, Some(request), ViewHost::default())
    }

    fn create(state: EditorState, request: Option<ScrollRequest>, host: ViewHost) -> Self {
        let viewport = Viewport::complete(state.text());
        let scroll_request = request.and_then(|request| request.clip(state.text()));
        let mut history = History::new(state);
        let mut viewport_worker = ConfiguredViewport::default();
        viewport_worker.sync(history.state_mut(), None, None, 0);
        let mut configured = ConfiguredPlugins::default();
        configured.refresh(
            PluginContext {
                state: history.state(),
                viewport: &viewport,
                focused: false,
                host: &host,
            },
            None,
        );
        Self {
            history,
            host,
            viewport,
            measurements: None,
            viewport_worker,
            scroll_request,
            scroll_anchor: ScrollAnchor::default(),
            text_drag: TextDrag::default(),
            tab_focus: TabFocusMode::default(),
            focused: false,
            revision: 0,
            next_plugin: 0,
            plugins: Vec::new(),
            configured,
        }
    }

    pub fn state(&self) -> &EditorState {
        self.history.state()
    }
    pub fn viewport(&self) -> &Viewport {
        &self.viewport
    }
    pub fn focused(&self) -> bool {
        self.focused
    }

    /// Replace the state and reset history, viewport and pending scroll. Drop
    /// the old plugins and construct the new state's configured plugins. This
    /// also discards any automatic scroll anchor. The host retains focus and
    /// must report geometry for the replacement text.
    /// Tab focus mode and incoming publications are retained, but the old
    /// viewport job, tickets, and text drag source are discarded.
    pub fn set_state(&mut self, state: EditorState) {
        self.configured.clear();
        for (_, mut plugin) in self.plugins.drain(..) {
            plugin.destroy();
        }
        self.viewport = Viewport::complete(state.text());
        self.measurements = None;
        self.viewport_worker = ConfiguredViewport::default();
        self.scroll_request = None;
        self.scroll_anchor = ScrollAnchor::default();
        self.end_text_drag();
        self.revision = self.revision.wrapping_add(1);
        self.history = History::new(state);
        self.viewport_worker
            .sync(self.history.state_mut(), None, None, 0);
        self.refresh_configured();
    }

    fn refresh_configured(&mut self) {
        self.configured.refresh(
            PluginContext {
                state: self.history.state(),
                viewport: &self.viewport,
                focused: self.focused,
                host: &self.host,
            },
            None,
        );
    }

    /// Read the typed instance installed by an extension. A missing or failed
    /// plugin has no instance.
    pub fn plugin<A, P: ViewPlugin + 'static>(&self, kind: &ViewPluginType<A, P>) -> Option<&P> {
        self.configured.get(kind)
    }

    /// Set Tab focus mode. Pass `None` to toggle between enabled and disabled.
    /// Toggling from a temporary mode, even an expired one, disables it.
    /// A temporary request does not replace permanent enabled mode.
    pub fn set_tab_focus_mode(&mut self, mode: Option<TabFocusMode>) {
        self.tab_focus.configure(mode);
    }

    /// Run the observer phase, then the handler phase for an already-routed
    /// event. In each phase, live configured instances and static callbacks
    /// follow extension precedence. Plugins added directly to this view run
    /// after the configured entries. Disabled and removed plugins do not run.
    /// The editor's default runs last unless a handler accepts or cancels the event.
    ///
    /// Use [`events::HostEvent::keydown`] to apply Tab focus mode. During this
    /// mode, Tab and Shift+Tab bypass both phases and the editor's default.
    /// This returns `false` without canceling the event, so the host can move
    /// focus in its normal order. An unhandled, uncanceled Escape starts a
    /// two-second window unless the mode is already permanently enabled.
    /// This does not route, defer, or apply the host's event.
    pub fn run_host_event(
        &mut self,
        event: &mut events::HostEvent<'_>,
        default_handler: impl FnOnce(&mut events::HostEvent<'_>) -> bool,
    ) -> bool {
        if let Some((key, time)) = event.focus_key
            && self.tab_focus.bypass(key, time)
        {
            return false;
        }
        let history_start = events::HistoryInput::from_event(event).and_then(|_| {
            let state = self.state();
            (!state.read_only() && !event.default_prevented()).then(|| state.clone())
        });
        let mut replay_report = None;
        let accepted = if let Some(start) = &history_start {
            route_host_event(
                start,
                &mut self.configured,
                &mut self.plugins,
                event,
                default_handler,
                &mut |input| {
                    let result = match input {
                        events::HistoryInput::Undo => self.history.undo_reporting(true),
                        events::HistoryInput::Redo => self.history.redo_reporting(true),
                    };
                    replay_report = result.map(|(_, report)| report);
                    replay_report.is_some()
                },
            )
        } else {
            route_host_event(
                self.history.state(),
                &mut self.configured,
                &mut self.plugins,
                event,
                default_handler,
                &mut |_| false,
            )
        };
        if let (Some(start), Some(report)) = (history_start, replay_report) {
            self.report_history_replay(start, report);
        }
        if !accepted
            && !event.default_prevented()
            && let Some((key, time)) = event.focus_key
        {
            self.tab_focus.unhandled_key(key, time);
        }
        accepted
    }

    /// Capture a vertical anchor before a transaction updates the editor's own
    /// scroller layout. Use measurements for the current document. The lookup receives
    /// a scaled height relative to the start of the content, without padding.
    /// Near the bottom, no block lookup is needed. Accepted edits map a block
    /// anchor with before association. Rejected updates do not map it.
    ///
    /// A new sample replaces the old anchor. Invalid or missing geometry and
    /// a pending reveal or snapshot discard it and return `false`.
    pub fn capture_scroll_anchor(
        &mut self,
        geometry: ScrollAnchorGeometry,
        line_at_height: impl FnOnce(f64) -> Option<ScrollBlock>,
    ) -> bool {
        let text = self.history.state().text();
        self.scroll_anchor.capture(
            self.scroll_request.is_some(),
            geometry,
            |pos| text.is_valid_range(pos..pos),
            line_at_height,
        )
    }

    /// Prepare the anchor before the first round of a measurement pass. Retain
    /// a captured anchor if the scaled offset moved by at most one unit. If
    /// there is no anchor, or the offset moved further, sample again using the
    /// current document and its pre-measurement geometry (which can be estimated).
    /// This also initializes an anchor in a layout pass without a transaction.
    /// A pending reveal or snapshot suppresses anchoring. Return `true` if an
    /// anchor is ready. Replace the previous sample if the scroller changed.
    pub fn prepare_scroll_anchor(
        &mut self,
        geometry: ScrollAnchorGeometry,
        line_at_height: impl FnOnce(f64) -> Option<ScrollBlock>,
    ) -> bool {
        let text = self.history.state().text();
        self.scroll_anchor.prepare(
            self.scroll_request.is_some(),
            geometry,
            |pos| text.is_valid_range(pos..pos),
            line_at_height,
        )
    }

    /// Take an automatic adjustment after a stable measurement round with a
    /// nonzero client height and no pending measurement writes. Pass the new
    /// vertical scale and scaled document height (before padding or compression).
    /// The lookup returns the scaled top of the block containing the supplied
    /// byte position, excluding padding.
    ///
    /// Consume the anchor even if there is no adjustment. Movement of at most
    /// one unscaled unit does not need a correction. Accepted reveals and
    /// snapshots discard the old anchor. The host applies the result and owns
    /// measurement, scheduling, and any follow-up round.
    pub fn take_scroll_anchor_adjustment(
        &mut self,
        scale_y: f64,
        height_map_height: f64,
        line_top_at: impl FnOnce(usize) -> Option<f64>,
    ) -> Option<ScrollAnchorAdjustment> {
        let text = self.history.state().text();
        self.scroll_anchor.take_adjustment(
            scale_y,
            height_map_height,
            |pos| text.is_valid_range(pos..pos),
            line_top_at,
        )
    }

    /// Take the last accepted scroll request at its current document position.
    /// The host consumes it when it has a layout for the current document.
    pub fn take_scroll_request(&mut self) -> Option<ScrollRequest> {
        self.scroll_request.take()
    }

    /// Take a range reveal request. Leave a pending snapshot in the view.
    pub fn take_scroll_target(&mut self) -> Option<ScrollTarget> {
        let Some(ScrollRequest::Reveal(target)) = self.scroll_request else {
            return None;
        };
        self.scroll_request = None;
        Some(target)
    }

    /// Take a scroll restoration request. Leave a pending range reveal in the view.
    pub fn take_scroll_snapshot(&mut self) -> Option<ScrollSnapshot> {
        let Some(ScrollRequest::Restore(snapshot)) = self.scroll_request else {
            return None;
        };
        self.scroll_request = None;
        Some(snapshot)
    }
    /// A serial number that changes when an edit changes the document or the view replaces its state.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn add_plugin(&mut self, plugin: impl ViewPlugin + 'static) -> PluginId {
        let id = PluginId(self.next_plugin);
        self.next_plugin = self
            .next_plugin
            .checked_add(1)
            .expect("view plugin IDs exhausted");
        self.plugins.push((id, Box::new(plugin)));
        id
    }

    /// Create a plugin from the current view. Report a construction error to
    /// the configured sink and leave the plugin list unchanged.
    pub fn try_add_plugin<P: ViewPlugin + 'static>(
        &mut self,
        create: impl FnOnce(&Self) -> Result<P, ViewException>,
    ) -> Option<PluginId> {
        match create(self) {
            Ok(plugin) => Some(self.add_plugin(plugin)),
            Err(exception) => {
                log_exception(
                    self.state(),
                    &exception.with_context("view plugin construction"),
                );
                None
            }
        }
    }

    pub fn remove_plugin(&mut self, id: PluginId) -> bool {
        let Some(index) = self.plugins.iter().position(|(key, _)| *key == id) else {
            return false;
        };
        let (_, mut plugin) = self.plugins.remove(index);
        plugin.destroy();
        true
    }

    /// Report geometry without changing the last reported focus. Hosts using
    /// [`Self::set_focus`] can call this from layout without dispatching effects.
    pub fn set_viewport_geometry(&mut self, viewport: Viewport) -> Result<(), EditError> {
        self.set_viewport(viewport, self.focused)
    }

    /// Report layout and focus without dispatching a focus transaction. Hosts
    /// that use focus effect providers should report focus through [`Self::set_focus`].
    pub fn set_viewport(&mut self, viewport: Viewport, focused: bool) -> Result<(), EditError> {
        self.report_viewport(viewport, focused, true, None)
    }

    /// Report a measured layout, even if the viewport and focus did not move.
    /// The first valid sample reports a geometry change. A later report uses
    /// the last effective scales and the host's block and text-metric flags.
    /// Invalid measurements or viewport offsets leave the view unchanged.
    /// Like [`Self::set_viewport`], this does not dispatch a focus transaction.
    pub fn set_measured_layout(
        &mut self,
        viewport: Viewport,
        focused: bool,
        measurements: ViewMeasurements,
    ) -> Result<(), EditError> {
        self.report_viewport(viewport, focused, true, Some(measurements))
    }

    fn report_viewport(
        &mut self,
        viewport: Viewport,
        focused: bool,
        measured: bool,
        measurements: Option<ViewMeasurements>,
    ) -> Result<(), EditError> {
        validate_viewport(self.state().text(), &viewport)?;
        let layout = if let Some(sample) = measurements {
            sample.validate()?;
            let (effective, flags) = sample.compare(self.measurements);
            self.measurements = Some(effective);
            flags
        } else {
            LayoutFlags::default()
        };
        self.viewport_worker.has_geometry |= measured;
        let focus_changed = focused != self.focused;
        if !focus_changed && self.viewport == viewport && !layout.any() {
            return Ok(());
        }
        let previous = std::mem::replace(&mut self.viewport, viewport);
        self.focused = focused;
        if let Some(start_state) = self.previous_state() {
            let changes = ChangeSet::default().desc(start_state.text().len())?;
            self.notify_details(
                &start_state,
                &changes,
                &previous,
                UpdateDetails {
                    focus_changed,
                    layout,
                    ..Default::default()
                },
            );
        }
        Ok(())
    }

    /// Dispatch the configured effects for a change in native focus, before
    /// publishing one focus update. Call outside paint with the current host
    /// metadata. Filters and history apply as for other transactions. An error
    /// leaves the reported focus and editor state unchanged.
    pub fn set_focus(&mut self, focused: bool, metadata: M) -> Result<M, EditError> {
        self.set_focus_checked(focused, metadata, |_| Ok(()))
    }

    /// As [`Self::set_focus`], with a host check after filters and extenders.
    /// For example, a Markdown host can reject a filter that adds a text edit.
    /// The check runs only when a focus transaction exists. A rejected focus
    /// can still be reported without effects by [`Self::set_viewport`].
    pub fn set_focus_checked(
        &mut self,
        focused: bool,
        metadata: M,
        check: impl FnOnce(&Transaction) -> Result<(), EditError>,
    ) -> Result<M, EditError> {
        if self.focused == focused {
            return Ok(metadata);
        }
        let Some(transaction) = focus_change_transaction(self.state(), self.focused, focused)?
        else {
            self.report_viewport(self.viewport.clone(), focused, false, None)?;
            return Ok(metadata);
        };
        let previous = self.state().clone();
        let transaction = previous.filter_transaction(transaction)?;
        check(&transaction)?;
        let length = previous.text().len();
        let (result, accepted) = self.history.update_resolved_reporting(
            transaction.clone(),
            metadata.clone(),
            |_| (None, metadata),
            true,
        )?;
        self.focused = focused;
        let step =
            TransactionStep::accepted(previous.clone(), self.state(), transaction, &accepted);
        self.report_transition(
            Some(previous),
            accepted,
            length,
            Transition::Transactions {
                steps: &[step],
                input: false,
                focus_changed: true,
            },
        );
        Ok(result)
    }

    pub fn update(
        &mut self,
        transaction: Transaction,
        metadata: M,
        finish: impl FnOnce(&EditorState) -> (Option<EditorSelection>, M),
    ) -> Result<M, EditError> {
        self.update_checked(transaction, metadata, |_| Ok(()), finish)
    }

    /// Apply filters and extenders once, then check the resolved transaction
    /// against host rules. A rejected check does not apply edits, effects,
    /// selection, or history and does not notify view plugins.
    pub fn update_checked(
        &mut self,
        transaction: Transaction,
        metadata: M,
        check: impl FnOnce(&Transaction) -> Result<(), EditError>,
        finish: impl FnOnce(&EditorState) -> (Option<EditorSelection>, M),
    ) -> Result<M, EditError> {
        let transaction = self.state().filter_transaction(transaction)?;
        check(&transaction)?;
        // An accepted transaction can install a listener through a filter,
        // even if neither the old state nor the requested effects list it.
        let previous = self.state().clone();
        let length = previous.text().len();
        let (result, accepted) =
            self.history
                .update_resolved_reporting(transaction.clone(), metadata, finish, true)?;
        let step =
            TransactionStep::accepted(previous.clone(), self.state(), transaction, &accepted);
        self.report_transition(
            Some(previous),
            accepted,
            length,
            Transition::Transactions {
                steps: &[step],
                input: false,
                focus_changed: false,
            },
        );
        Ok(result)
    }

    pub fn set_selection(&mut self, selection: EditorSelection) -> Result<(), EditError> {
        let previous = self.previous_state();
        self.history.set_selection(selection)?;
        self.report_transition(
            previous,
            UpdateReport {
                selection_set: true,
                ..Default::default()
            },
            self.state().text().len(),
            Transition::Direct,
        );
        Ok(())
    }

    pub fn start_group(&mut self) {
        self.history.start_group();
    }
    pub fn end_group(&mut self) {
        self.history.end_group();
    }
    pub fn undo_depth(&self) -> usize {
        self.history.undo_depth()
    }
    pub fn redo_depth(&self) -> usize {
        self.history.redo_depth()
    }
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }
    pub fn undo(&mut self) -> Option<M> {
        self.replay(false, None)
    }
    pub fn redo(&mut self) -> Option<M> {
        self.replay(true, None)
    }

    pub fn can_undo_selection(&self) -> bool {
        self.history.can_undo_selection()
    }
    pub fn can_redo_selection(&self) -> bool {
        self.history.can_redo_selection()
    }

    /// Replay a selection step, or replay an edit if there is no selection step.
    /// A selection-only step returns the caller's current metadata.
    pub fn undo_selection(&mut self, metadata: M) -> Option<M> {
        self.replay(false, Some(metadata))
    }

    pub fn redo_selection(&mut self, metadata: M) -> Option<M> {
        self.replay(true, Some(metadata))
    }

    fn replay(&mut self, redo: bool, selection: Option<M>) -> Option<M> {
        // A replayed effect can install a listener that only exists in the
        // resulting state. Keep the start snapshot for that listener too.
        let previous = self.state().clone();
        let (metadata, accepted) = match (redo, selection) {
            (false, Some(current)) => self.history.undo_selection_reporting(current, true),
            (true, Some(current)) => self.history.redo_selection_reporting(current, true),
            (false, None) => self.history.undo_reporting(true),
            (true, None) => self.history.redo_reporting(true),
        }?;
        self.report_history_replay(previous, accepted);
        Some(metadata)
    }

    fn report_history_replay(&mut self, previous: EditorState, mut accepted: UpdateReport) {
        let length = previous.text().len();
        let transaction = accepted
            .replayed_transaction
            .take()
            .expect("reporting a history replay");
        let step =
            TransactionStep::accepted(previous.clone(), self.state(), transaction, &accepted);
        self.report_transition(
            Some(previous),
            accepted,
            length,
            Transition::Transactions {
                steps: &[step],
                input: false,
                focus_changed: false,
            },
        );
    }

    fn previous_state(&self) -> Option<EditorState> {
        (!self.plugins.is_empty()
            || !self.configured.is_empty()
            || plugins::has_listeners(self.state()))
        .then(|| self.state().clone())
    }

    fn report_transition(
        &mut self,
        start: Option<EditorState>,
        accepted: UpdateReport,
        length: usize,
        mode: Transition<'_>,
    ) {
        let (margin, focus_changed, transactions, input_steps) = match mode {
            Transition::Direct => (CursorScrollMargin::default(), false, &[][..], &[][..]),
            Transition::Transactions {
                steps,
                input,
                focus_changed,
            } => (
                CursorScrollMargin::configured(&steps[0].start_state),
                focus_changed,
                steps,
                if input { steps } else { &[] },
            ),
        };
        let changes = accepted.changes.as_ref().map(|changes| {
            changes
                .desc(length)
                .expect("accepted changes have valid lengths")
        });
        // A cancellation can leave the composed changes empty after a step
        // removed the old parser publication. In that case sync the worker too.
        let syntax_changes = changes.as_ref().filter(|changes| {
            !changes.is_empty()
                || transactions
                    .iter()
                    .any(|step| !step.transaction.changes().is_empty())
        });
        self.viewport_worker.sync(
            self.history.state_mut(),
            start.as_ref(),
            syntax_changes,
            self.viewport.interval().end,
        );
        let explicit_scroll = explicit_scroll(&accepted.effects);
        if start.is_none()
            && accepted.changes.is_none()
            && explicit_scroll.is_none()
            && !accepted.scroll_into_view
        {
            self.refresh_configured();
            return;
        }
        let changes = changes.unwrap_or_else(|| {
            ChangeSet::default()
                .desc(length)
                .expect("unchanged document length")
        });
        let previous = self.viewport.clone();
        if !changes.is_empty() {
            self.viewport = self.viewport.map(&changes);
            self.text_drag.map(&changes);
            self.scroll_anchor
                .map(|pos, assoc, mode| changes.map_pos(pos, assoc, mode));
            self.revision = self.revision.wrapping_add(1);
        }
        if transactions.is_empty() {
            self.scroll_request = transition_scroll(
                self.scroll_request,
                &changes,
                explicit_scroll,
                accepted.scroll_into_view,
                self.state(),
                margin,
            );
        } else {
            for step in transactions {
                let transaction = &step.transaction;
                let changes = transaction
                    .changes()
                    .desc(step.start_state.text().len())
                    .expect("accepted step has valid lengths");
                self.scroll_request = transition_scroll(
                    self.scroll_request,
                    &changes,
                    self::explicit_scroll(transaction.effects()),
                    transaction.scroll_into_view(),
                    &step.state,
                    margin,
                );
            }
        }
        if self.scroll_request.is_some() {
            self.scroll_anchor = ScrollAnchor::default();
        }
        if let Some(start) = start {
            self.notify_details(
                &start,
                &changes,
                &previous,
                UpdateDetails {
                    selection_set: accepted.selection_set,
                    focus_changed,
                    effects: &accepted.effects,
                    input_steps,
                    transactions,
                    layout: LayoutFlags::default(),
                },
            );
        } else {
            // A newly installed constructor sees the mapped viewport of the accepted state.
            self.refresh_configured();
        }
    }

    fn notify(
        &mut self,
        previous: &EditorState,
        changes: &ChangeDesc,
        viewport: &Viewport,
        selection_set: bool,
        focus_changed: bool,
        effects: &[StateEffect],
    ) {
        self.notify_details(
            previous,
            changes,
            viewport,
            UpdateDetails {
                selection_set,
                focus_changed,
                effects,
                ..Default::default()
            },
        );
    }

    fn notify_details(
        &mut self,
        previous: &EditorState,
        changes: &ChangeDesc,
        viewport: &Viewport,
        details: UpdateDetails<'_>,
    ) {
        let update = ViewUpdate {
            start_state: previous,
            state: self.history.state(),
            changes,
            effects: details.effects,
            input_steps: details.input_steps,
            transactions: details.transactions,
            start_viewport: viewport,
            viewport: &self.viewport,
            selection_set: details.selection_set,
            viewport_changed: viewport.visible_ranges() != self.viewport.visible_ranges(),
            height_changed: details.layout.height,
            layout_changed: details.layout.geometry,
            focus_changed: details.focus_changed
                || details
                    .transactions
                    .iter()
                    .any(|step| step.transaction.is_focus_change()),
            focused: self.focused,
        };
        self.configured.refresh(
            PluginContext::from_update(&update, &self.host),
            Some(&update),
        );
        self.plugins
            .retain_mut(|(_, plugin)| match plugin.try_update(&update) {
                Ok(()) => true,
                Err(exception) => {
                    log_exception(update.state, &exception.with_context("view plugin update"));
                    plugin.destroy();
                    false
                }
            });
        plugins::notify_listeners(&update);
    }
}

fn route_host_event(
    state: &EditorState,
    configured: &mut ConfiguredPlugins,
    plugins: &mut [(PluginId, Box<dyn ViewPlugin>)],
    event: &mut events::HostEvent<'_>,
    default_handler: impl FnOnce(&mut events::HostEvent<'_>) -> bool,
    replay: &mut dyn FnMut(events::HistoryInput) -> bool,
) -> bool {
    configured.observe_host_event(state, event);
    for (_, plugin) in &mut *plugins {
        events::observer_result(state, plugin.observe_host_event(state, event));
    }
    if configured.handle_host_event(state, event, replay) {
        return true;
    }
    for (_, plugin) in plugins {
        if event.default_prevented() {
            return false;
        }
        let result = plugin.handle_host_event(state, event);
        if events::handler_result(state, event, result) {
            return true;
        }
    }
    events::run_default(event, default_handler)
}

fn explicit_scroll(effects: &[StateEffect]) -> Option<ScrollRequest> {
    effects.iter().rev().find_map(|effect| {
        effect
            .get(&SCROLL_INTO_VIEW)
            .copied()
            .map(ScrollRequest::Reveal)
            .or_else(|| {
                effect
                    .get(&SCROLL_SNAPSHOT)
                    .copied()
                    .map(ScrollRequest::Restore)
            })
    })
}

fn transition_scroll(
    mut request: Option<ScrollRequest>,
    changes: &ChangeDesc,
    explicit: Option<ScrollRequest>,
    reveal_selection: bool,
    state: &EditorState,
    margin: CursorScrollMargin,
) -> Option<ScrollRequest> {
    if !changes.is_empty() {
        request = request.and_then(|request| request.map(changes));
    }
    if reveal_selection {
        let main = state.selection().main();
        let range = if main.is_empty() {
            main
        } else {
            let side = if main.head() > main.anchor() {
                Assoc::Before
            } else {
                Assoc::After
            };
            EditorSelection::cursor(main.head(), Some(side), None, None)
        };
        request = Some(ScrollRequest::Reveal(ScrollTarget {
            x_margin: margin.x,
            y_margin: margin.y,
            ..ScrollTarget::new(range)
        }));
    }
    explicit
        .and_then(|request| request.clip(state.text()))
        .or(request)
}

impl<M> Drop for EditorView<M> {
    fn drop(&mut self) {
        for (_, plugin) in &mut self.plugins {
            plugin.destroy();
        }
    }
}
