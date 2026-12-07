use std::sync::Arc;

use codemirror_state::{
    EditError,
    utf16::{ChangeSet, EditorState, PreparedTransaction, Transaction, TransactionSpec},
};

use super::{
    super::{events::run_default, layout::LayoutFlags, scroll::anchor::ScrollAnchor},
    ANNOUNCE, CURSOR_SCROLL_MARGIN, PluginContext, SCROLL_INTO_VIEW, SCROLL_SNAPSHOT,
    ScrollAnchorAdjustment, ScrollAnchorGeometry, ScrollBlock, ScrollRequest, ScrollSnapshot,
    ScrollTarget, ViewException, ViewMeasurements, ViewPlugin, ViewPluginType, Viewport,
    events::HostEvent,
    focus::{focus_change_transaction, has_focus_marker},
    listeners::{log_exception, notify},
    plugins::Plugins,
};

/// An accepted state transaction bound to its exact starting snapshot.
/// The changes use the starting document's units. The applied transaction's
/// state, inverse, and effects use the result's coordinates.
#[derive(Debug)]
pub struct TransactionStep {
    start: EditorState,
    changes: ChangeSet,
    selection_set: bool,
    transaction: Transaction,
}

impl TransactionStep {
    /// Evaluate and apply the candidate once. This calls state field acceptance
    /// hooks. A subsequent view update does not call them again.
    pub fn apply(candidate: PreparedTransaction<'_>) -> Result<Self, EditError> {
        Ok(Self {
            start: candidate.start().clone(),
            changes: candidate.plan().changes.clone(),
            selection_set: candidate.plan().selection.is_some(),
            transaction: candidate.apply()?,
        })
    }

    pub fn start(&self) -> &EditorState {
        &self.start
    }

    pub fn changes(&self) -> &ChangeSet {
        &self.changes
    }

    pub fn transaction(&self) -> &Transaction {
        &self.transaction
    }

    /// Whether an accepted spec explicitly set a selection, even if unchanged.
    pub fn selection_set(&self) -> bool {
        self.selection_set
    }
}

/// Accepted transactions published together by a lossless view.
/// A transaction's effects stay in that transaction's result coordinates.
#[derive(Debug)]
pub struct ViewUpdate {
    start: EditorState,
    state: EditorState,
    changes: ChangeSet,
    transactions: Vec<TransactionStep>,
    focused: bool,
    focus_changed: bool,
    start_viewport: Viewport,
    viewport: Viewport,
    layout: LayoutFlags,
    view_reset: bool,
}

type BlockChange = fn(&ViewUpdate) -> bool;
static BLOCK_CHANGES: std::sync::LazyLock<
    codemirror_state::utf16::Facet<BlockChange, Vec<BlockChange>>,
> = std::sync::LazyLock::new(codemirror_state::utf16::Facet::collect);

/// Report an accepted change to block decorations in the transaction's own
/// update, before plugins and listeners run. A zero-height block still counts.
pub fn block_height_change(check: fn(&ViewUpdate) -> bool) -> codemirror_state::utf16::Extension {
    BLOCK_CHANGES.of(check)
}

impl ViewUpdate {
    pub fn start_state(&self) -> &EditorState {
        &self.start
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    /// The composed edit between these snapshots, including inserted text.
    pub fn changes(&self) -> &ChangeSet {
        &self.changes
    }

    /// The accepted steps in dispatch order, each in its own coordinates.
    pub fn transactions(&self) -> &[TransactionStep] {
        &self.transactions
    }

    pub fn doc_changed(&self) -> bool {
        !self.changes.is_empty()
    }

    pub fn selection_set(&self) -> bool {
        self.transactions.iter().any(TransactionStep::selection_set)
    }

    /// A change to only the enclosing viewport interval is an empty report.
    pub fn is_empty(&self) -> bool {
        self.transactions.is_empty()
            && !self.focus_changed()
            && !self.viewport_changed()
            && !self.geometry_changed()
    }

    /// The last focus value reported by the host.
    pub fn focused(&self) -> bool {
        self.focused
    }

    /// Whether the host reported new focus or a transaction marked a focus change.
    /// A marker alone does not change the host's last reported value.
    pub fn focus_changed(&self) -> bool {
        self.focus_changed
    }

    pub fn start_viewport(&self) -> &Viewport {
        &self.start_viewport
    }

    pub fn viewport(&self) -> &Viewport {
        &self.viewport
    }

    /// Whether the visible ranges changed, including when only their offsets
    /// changed. A change to the enclosing interval alone does not set this flag.
    pub fn viewport_changed(&self) -> bool {
        self.start_viewport.visible_ranges() != self.viewport.visible_ranges()
    }

    /// Whether the visible ranges changed beyond mapping the endpoints through
    /// the update's document changes. Splitting or joining ranges counts as movement.
    pub fn viewport_moved(&self) -> bool {
        self.viewport
            .moved_from(&self.start_viewport, self.changes.desc())
    }

    pub fn height_changed(&self) -> bool {
        self.layout.height
    }

    pub fn geometry_changed(&self) -> bool {
        self.doc_changed() || self.layout.any()
    }

    /// Whether a change in phrase maps reset the view. The host should
    /// discard its measurements and rebuild the presentation. The update
    /// retains the accepted transactions but does not notify listeners.
    pub fn view_reset(&self) -> bool {
        self.view_reset
    }

    /// Lossless announcement text in dispatch order. The host decides whether
    /// and when to present it. No other effects are mapped by this query.
    pub fn announcements(&self) -> impl Iterator<Item = &[u16]> {
        self.transactions.iter().flat_map(|step| {
            step.transaction
                .effects
                .iter()
                .filter_map(|effect| effect.get(&ANNOUNCE).map(Vec::as_slice))
        })
    }
}

/// A host-driven view state and its accepted transaction batches. It runs
/// configured plugin lifecycle callbacks, routed event callbacks, and listeners.
/// It does not measure layout, route input, or deliver accessibility announcements. Install
/// history in the state, and apply its prepared replay through this view.
#[derive(Debug)]
pub struct EditorView {
    state: EditorState,
    host: super::super::ViewHost,
    focused: bool,
    viewport: Viewport,
    measurements: Option<ViewMeasurements>,
    pub(crate) placement: Option<super::display::geometry::Placement>,
    scroll_request: Option<ScrollRequest>,
    scroll_anchor: ScrollAnchor,
    plugins: Plugins,
}

impl EditorView {
    pub fn new(state: EditorState) -> Self {
        Self::create(state, None, Default::default())
    }

    /// Bind plugin constructors to this host across state replacement.
    pub fn new_with_host(state: EditorState, host: super::super::ViewHost) -> Self {
        Self::create(state, None, host)
    }

    /// Create a view with an initial request, clipped to the state's document.
    pub fn new_with_scroll(state: EditorState, request: ScrollRequest) -> Self {
        Self::create(state, Some(request), Default::default())
    }

    fn create(
        state: EditorState,
        request: Option<ScrollRequest>,
        host: super::super::ViewHost,
    ) -> Self {
        let viewport = Viewport::complete(state.text());
        let scroll_request = request.map(|request| request.clip(state.text()));
        let mut view = Self {
            state,
            host,
            focused: false,
            viewport,
            measurements: None,
            placement: None,
            scroll_request,
            scroll_anchor: ScrollAnchor::default(),
            plugins: Plugins::default(),
        };
        view.refresh_plugins(None);
        view
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    pub fn viewport(&self) -> &Viewport {
        &self.viewport
    }

    /// Capture a vertical anchor before changing the editor's own scroller layout.
    /// The lookup receives a scaled height relative to the content, without
    /// padding. No lookup is needed near the bottom. Use positions in the
    /// current document's UTF-16 units, including inside surrogate pairs.
    /// Accepted changes map the anchor with before association. An accepted
    /// reveal or restore, or a state reset, discards it.
    ///
    /// Replace the previous sample. Invalid or missing geometry, or a pending
    /// reveal or restore, clears the anchor and returns `false`.
    pub fn capture_scroll_anchor(
        &mut self,
        geometry: ScrollAnchorGeometry,
        line_at_height: impl FnOnce(f64) -> Option<ScrollBlock>,
    ) -> bool {
        let len = self.state.text().len();
        self.scroll_anchor.capture(
            self.scroll_request.is_some(),
            geometry,
            |pos| pos <= len,
            line_at_height,
        )
    }

    /// Prepare the anchor before measuring. Retain it if the scaled scroll
    /// offset moved by at most one unit. Otherwise sample the current document
    /// with the pre-measurement geometry, which can be estimated. This also
    /// initializes an anchor without a transaction. Return `false` if a reveal
    /// or restore is pending or if no valid sample is available.
    pub fn prepare_scroll_anchor(
        &mut self,
        geometry: ScrollAnchorGeometry,
        line_at_height: impl FnOnce(f64) -> Option<ScrollBlock>,
    ) -> bool {
        let len = self.state.text().len();
        self.scroll_anchor.prepare(
            self.scroll_request.is_some(),
            geometry,
            |pos| pos <= len,
            line_at_height,
        )
    }

    /// Consume the anchor after a stable measurement round with a nonzero
    /// client height and no pending measurement writes. Pass the new vertical
    /// scale and scaled document height, without padding or compression. The
    /// lookup returns the scaled top of the block containing the supplied
    /// UTF-16 position, excluding padding.
    ///
    /// Return no correction for movement of at most one unscaled unit. The
    /// host applies and clamps any correction and schedules further measurements.
    pub fn take_scroll_anchor_adjustment(
        &mut self,
        scale_y: f64,
        height_map_height: f64,
        line_top_at: impl FnOnce(usize) -> Option<f64>,
    ) -> Option<ScrollAnchorAdjustment> {
        let len = self.state.text().len();
        self.scroll_anchor.take_adjustment(
            scale_y,
            height_map_height,
            |pos| pos <= len,
            line_top_at,
        )
    }

    /// Take the pending request in the current document's units. Unclaimed
    /// requests map through later edits. A state reset clears them. The host
    /// supplies geometry and moves the scroller.
    pub fn take_scroll_request(&mut self) -> Option<ScrollRequest> {
        self.scroll_request.take()
    }

    /// Take a range reveal request. Leave a pending restore in the view.
    pub fn take_scroll_target(&mut self) -> Option<ScrollTarget> {
        let Some(ScrollRequest::Reveal(target)) = self.scroll_request else {
            return None;
        };
        self.scroll_request = None;
        Some(target)
    }

    /// Take a scroll restoration request. Leave a pending reveal in the view.
    pub fn take_scroll_snapshot(&mut self) -> Option<ScrollSnapshot> {
        let Some(ScrollRequest::Restore(snapshot)) = self.scroll_request else {
            return None;
        };
        self.scroll_request = None;
        Some(snapshot)
    }

    /// Get the current plugin value, if it is installed and has not failed.
    pub fn plugin<A, P: ViewPlugin + 'static>(
        &self,
        definition: &ViewPluginType<A, P>,
    ) -> Option<&P> {
        self.plugins.get(definition)
    }

    /// Access this view's live plugin, for example to deliver a timer or
    /// provider reply. Release the borrow before dispatching a transaction.
    pub fn plugin_mut<A, P: ViewPlugin + 'static>(
        &mut self,
        definition: &ViewPluginType<A, P>,
    ) -> Option<&mut P> {
        self.plugins.get_mut(definition)
    }

    /// Run all observers, then handlers, for an event already routed by the
    /// host. Static callbacks and plugin instances share extension precedence
    /// in each pass. If no handler accepts or cancels the event, call the host
    /// default. A `true` return means acceptance, not necessarily cancellation.
    /// Callbacks use the current snapshot. Queue other view updates until
    /// after this call. Installed history can publish one accepted replay.
    /// The host owns event routing and delivery.
    pub fn run_host_event(
        &mut self,
        event: &mut HostEvent<'_>,
        default_handler: impl FnOnce(&mut HostEvent<'_>) -> bool,
    ) -> bool {
        self.plugins.observe_host_event(&self.state, event);
        let (accepted, replay) = self.plugins.handle_host_event(&self.state, event);
        if let Some(step) = replay
            && let Err(error) = self.update([step])
        {
            log_exception(
                &self.state,
                &ViewException::new(format!("history input: {error:?}"))
                    .with_context("view event handler"),
            );
            return false;
        }
        accepted || run_default(event, default_handler)
    }

    /// Replace the state and discard measured geometry, pending scroll, and the
    /// automatic scroll anchor.
    /// Destroy and recreate all configured plugins, including disabled plugins.
    /// Keep host focus. This does not create a transaction or call listeners.
    pub fn set_state(&mut self, state: EditorState) {
        self.plugins.clear(&self.state);
        self.viewport = Viewport::complete(state.text());
        self.measurements = None;
        self.placement = None;
        self.scroll_request = None;
        self.scroll_anchor = ScrollAnchor::default();
        self.state = state;
        self.refresh_plugins(None);
    }

    fn refresh_plugins(&mut self, update: Option<&ViewUpdate>) {
        self.plugins.refresh(
            PluginContext {
                state: &self.state,
                host: &self.host,
                viewport: &self.viewport,
                focused: self.focused,
            },
            update,
        );
    }

    fn publish(&mut self, update: &ViewUpdate) {
        self.update_plugins(update);
        notify(update, || self.state.clone());
    }

    fn update_plugins(&mut self, update: &ViewUpdate) {
        if !update.view_reset() && !update.is_empty() {
            self.refresh_plugins(Some(update));
        }
    }

    /// Report visible geometry without dispatching a transaction or changing focus.
    /// A change to only the enclosing interval still produces an update.
    pub fn set_viewport(&mut self, viewport: Viewport) -> Result<Option<ViewUpdate>, EditError> {
        Ok(self
            .report_layout(viewport, None)?
            .map(|u| u.notify(|| self.state.clone())))
    }

    /// Report a measured layout in the current document. A first valid sample
    /// reports a geometry change. An invalid viewport or measurement leaves
    /// both the view and the last effective sample unchanged.
    pub fn set_measured_layout(
        &mut self,
        viewport: Viewport,
        measurements: ViewMeasurements,
    ) -> Result<Option<ViewUpdate>, EditError> {
        Ok(self
            .set_measured_layout_deferred(viewport, measurements)?
            .map(|u| u.notify(|| self.state.clone())))
    }

    /// Install a host measurement and run plugins. Release the view borrow
    /// before notifying listeners that can dispatch into this view.
    pub fn set_measured_layout_deferred(
        &mut self,
        viewport: Viewport,
        measurements: ViewMeasurements,
    ) -> Result<Option<PendingViewUpdate>, EditError> {
        self.report_layout(viewport, Some(measurements))
    }

    fn report_layout(
        &mut self,
        viewport: Viewport,
        measurements: Option<ViewMeasurements>,
    ) -> Result<Option<PendingViewUpdate>, EditError> {
        viewport.validate(self.state.text())?;
        let layout = if let Some(sample) = measurements {
            sample.validate()?;
            let (effective, flags) = sample.compare(self.measurements);
            self.measurements = Some(effective);
            flags
        } else {
            LayoutFlags::default()
        };
        if self.viewport == viewport && !layout.any() {
            return Ok(None);
        }
        let mut update = self.empty_update()?;
        self.placement = None;
        self.viewport = viewport;
        update.viewport = self.viewport.clone();
        update.layout = layout;
        self.update_plugins(&update);
        Ok(Some(PendingViewUpdate(update)))
    }

    fn empty_update(&self) -> Result<ViewUpdate, EditError> {
        Ok(ViewUpdate {
            start: self.state.clone(),
            state: self.state.clone(),
            changes: ChangeSet::of(self.state.text().len(), [])?,
            transactions: Vec::new(),
            focused: self.focused,
            focus_changed: false,
            start_viewport: self.viewport.clone(),
            viewport: self.viewport.clone(),
            layout: LayoutFlags::default(),
            view_reset: false,
        })
    }

    /// Report a transition observed by the host. Apply any configured effects
    /// before publishing one view update. If no provider contributes an effect,
    /// publish a focus-only update. An error leaves the view and its last
    /// reported focus unchanged. This method does not move platform focus.
    pub fn set_focus(&mut self, focused: bool) -> Result<Option<ViewUpdate>, EditError> {
        if self.focused == focused {
            return Ok(None);
        }
        let start = self.state.clone();
        match focus_change_transaction(&start, self.focused, focused)? {
            Some(candidate) => Ok(self
                .update_with_focus([TransactionStep::apply(candidate)?], focused)?
                .map(|u| u.notify(|| self.state.clone()))),
            None => {
                let mut update = self.empty_update()?;
                self.focused = focused;
                update.focused = focused;
                update.focus_changed = true;
                self.publish(&update);
                Ok(Some(update))
            }
        }
    }

    /// Resolve specs as one transaction and publish its result.
    pub fn dispatch(&mut self, specs: &[TransactionSpec<'_>]) -> Result<ViewUpdate, EditError> {
        let start = self.state.clone();
        self.dispatch_prepared(start.prepare_transaction(specs)?)
    }

    /// Publish a bound candidate, preserving any evaluated result. Reject a
    /// different starting snapshot before evaluating or accepting the plan.
    pub fn dispatch_prepared(
        &mut self,
        candidate: PreparedTransaction<'_>,
    ) -> Result<ViewUpdate, EditError> {
        if !self.state.same_snapshot(candidate.start()) {
            return Err(EditError::MismatchedSnapshot);
        }
        self.update([TransactionStep::apply(candidate)?])
            .map(|update| update.expect("one transaction"))
    }

    /// Publish an exact chain of already applied steps as one update. Reject
    /// the entire chain if one step does not start at the previous snapshot.
    /// State hooks for these steps have already run and are not rolled back.
    /// An empty chain does not produce an update.
    pub fn update(
        &mut self,
        steps: impl IntoIterator<Item = TransactionStep>,
    ) -> Result<Option<ViewUpdate>, EditError> {
        Ok(self
            .update_deferred(steps)?
            .map(|u| u.notify(|| self.state.clone())))
    }

    /// Accept the batch and run its view plugins, but do not call update listeners yet.
    /// Release the host's mutable view borrow, then call `PendingViewUpdate::notify`
    /// synchronously to permit listener dispatch into the same live view.
    pub fn update_deferred(
        &mut self,
        steps: impl IntoIterator<Item = TransactionStep>,
    ) -> Result<Option<PendingViewUpdate>, EditError> {
        self.update_with_focus(steps, self.focused)
    }

    /// Publish a prepared final transaction after an already evaluated prefix.
    /// Check the chain before evaluating the final state. Its fields may dispatch
    /// synchronously on the same view. As in EditorView.update, use the resulting
    /// live state as the update's start, without repeating the snapshot check.
    /// If reentry invalidated the viewport for a document change, the state
    /// is already installed when layout fails. No outer listeners run.
    /// `on_accept` exposes the accepted state to host handles before plugins run.
    pub fn update_candidate_deferred(
        view: &std::cell::RefCell<Self>,
        mut prefix: Vec<TransactionStep>,
        candidate: PreparedTransaction<'_>,
        on_accept: impl FnOnce(&EditorState),
    ) -> Result<PendingViewUpdate, EditError> {
        let busy = |_| codemirror_state::ConfigurationError::DependencyCycle;
        {
            let view = view.try_borrow_mut().map_err(busy)?;
            if !view.check_chain(&prefix)?.same_snapshot(candidate.start()) {
                return Err(EditError::MismatchedSnapshot);
            }
        }
        prefix.push(TransactionStep::apply(candidate)?);
        let mut view = view.try_borrow_mut().map_err(busy)?;
        let focus = view.focused;
        view.finish_batch(prefix, focus, on_accept)
    }

    fn check_chain<'a>(
        &'a self,
        steps: &'a [TransactionStep],
    ) -> Result<&'a EditorState, EditError> {
        let mut next = &self.state;
        for step in steps {
            if !next.same_snapshot(&step.start) {
                return Err(EditError::MismatchedSnapshot);
            }
            next = &step.transaction.state;
        }
        Ok(next)
    }

    fn update_with_focus(
        &mut self,
        steps: impl IntoIterator<Item = TransactionStep>,
        focused: bool,
    ) -> Result<Option<PendingViewUpdate>, EditError> {
        let transactions: Vec<_> = steps.into_iter().collect();
        if transactions.is_empty() {
            return Ok(None);
        }
        self.check_chain(&transactions)?;
        if transactions.iter().any(|s| !s.changes.is_empty()) {
            self.viewport.validate(self.state.text())?;
        }
        self.finish_batch(transactions, focused, |_| ()).map(Some)
    }

    fn finish_batch(
        &mut self,
        transactions: Vec<TransactionStep>,
        focused: bool,
        on_accept: impl FnOnce(&EditorState),
    ) -> Result<PendingViewUpdate, EditError> {
        let next = transactions
            .last()
            .expect("nonempty batch")
            .transaction
            .state
            .clone();
        // The steps form a validated chain. Its coordinates need not be those
        // of a nested update accepted during evaluation of the last field.
        let mut changes = ChangeSet::of(transactions[0].start.text().len(), [])?;
        for step in &transactions {
            changes = changes.compose(&step.changes)?;
        }
        on_accept(&next);
        let view_reset = !same_phrase_maps(&self.state, &next);
        let start = self.state.clone();
        let start_viewport = self.viewport.clone();
        let focus_changed = self.focused != focused || transactions.iter().any(has_focus_marker);
        self.focused = focused;
        self.placement = None;
        if view_reset {
            self.set_state(next);
        } else {
            self.scroll_request = scroll_request(self.scroll_request, &start, &transactions);
            self.state = next;
            if !changes.is_empty() {
                if self.viewport.interval().end > changes.length() {
                    return Err(EditError::InvalidRange);
                }
                self.viewport = self.viewport.map(changes.desc());
            }
            if self.scroll_request.is_some() {
                self.scroll_anchor = ScrollAnchor::default();
            } else if !changes.is_empty() {
                self.scroll_anchor
                    .map(|pos, assoc, mode| changes.map_pos(pos, assoc, mode));
            }
        }
        let mut update = ViewUpdate {
            start,
            state: self.state.clone(),
            changes,
            transactions,
            focused,
            focus_changed,
            start_viewport,
            viewport: self.viewport.clone(),
            layout: LayoutFlags::default(),
            view_reset,
        };
        if !view_reset {
            update.layout.height = update
                .state()
                .facet(&BLOCK_CHANGES)?
                .iter()
                .any(|f| f(&update));
        }
        self.update_plugins(&update);
        Ok(PendingViewUpdate(update))
    }
}

/// An accepted update whose listener phase has not run. The update keeps the
/// accepted snapshot, so nested dispatch cannot replace its configured listeners.
#[must_use = "notify listeners after releasing the mutable view borrow"]
#[derive(Debug)]
pub struct PendingViewUpdate(ViewUpdate);

impl PendingViewUpdate {
    /// Run measurement listeners after releasing the view. In the browser
    /// frame path the first listener exception escapes to the host instead
    /// of going to the transaction exception sink.
    pub fn notify_measurement(self) -> Result<ViewUpdate, ViewException> {
        super::listeners::run_listeners(&self.0, Err)?;
        Ok(self.0)
    }

    /// Run the accepted snapshot's listeners once. On error, read the live
    /// state for its exception sink: an earlier listener may have reconfigured it.
    pub fn notify(self, current_state: impl Fn() -> EditorState) -> ViewUpdate {
        notify(&self.0, current_state);
        self.0
    }
}

impl Drop for EditorView {
    fn drop(&mut self) {
        self.plugins.clear(&self.state);
    }
}

fn scroll_request(
    mut request: Option<ScrollRequest>,
    start: &EditorState,
    transactions: &[TransactionStep],
) -> Option<ScrollRequest> {
    for step in transactions {
        request = request.and_then(|request| request.map(step.changes().desc()));
        let transaction = step.transaction();
        if transaction.scroll_into_view {
            let margins = *start
                .facet(&CURSOR_SCROLL_MARGIN)
                .expect("typed cursor margins");
            request = Some(ScrollRequest::Reveal(ScrollTarget::caret(
                &transaction.state,
                margins,
            )));
        }
        if let Some(explicit) = transaction.effects.iter().rev().find_map(|effect| {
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
        }) {
            // The pinned view still has the batch's starting state here.
            request = Some(explicit.clip(start.text()));
        }
    }
    request
}

fn same_phrase_maps(before: &EditorState, after: &EditorState) -> bool {
    let before = before.config().phrase_maps();
    let after = after.config().phrase_maps();
    before.len() == after.len() && before.zip(after).all(|(a, b)| Arc::ptr_eq(a, b))
}
