use std::{ops::Range, sync::Arc};

use codemirror_state::{
    EditError,
    utf16::{ChangeSet, EditorState, TransactionChanges, TransactionPlan, TransactionSpec},
};
use codemirror_view::view::utf16::TransactionStep;

use super::{
    CollapseConfig, DiffConfig, Side, Utf16Chunk, Utf16DiffPolicy, Utf16MergePanePaint,
    revert_controls::Utf16RevertControls, utf16_collapse::CollapsedRanges,
    utf16_navigation::move_by_chunk,
};

/// A revert of one chunk into one side of an exact session snapshot.
#[derive(Clone, Debug)]
pub struct Utf16MergeRevert {
    snapshot: Arc<()>,
    index: usize,
    destination: Side,
}

/// Two editable lossless UTF-16 states with one shared list of chunks.
///
/// Dispatch to either side in the order of the edits. Coordinates are UTF-16
/// code units, including positions inside surrogate pairs. This session does
/// not install fields or plugins in either state, or supply rendering or layout.
#[derive(Debug)]
pub struct Utf16MergeSession {
    pub(super) states: [EditorState; 2],
    pub(super) chunks: Arc<[Utf16Chunk]>,
    policy: Utf16DiffPolicy,
    declared_gaps: bool,
    pub(super) paint: [PanePaintOptions; 2],
    pub(super) collapsed: [CollapsedRanges; 2],
    snapshot: Arc<()>,
    pub(super) revert_controls: Utf16RevertControls,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PanePaintOptions {
    pub highlight: bool,
    pub gutter: bool,
}
impl Default for PanePaintOptions {
    fn default() -> Self {
        Self {
            highlight: true,
            gutter: true,
        }
    }
}

impl Utf16MergeSession {
    /// Start with fresh chunks and no collapsed ranges.
    pub fn new(a: EditorState, b: EditorState, config: DiffConfig) -> Self {
        Self::with_diff_policy(a, b, config.into()).expect("built-in lossless diff")
    }

    pub fn with_diff_policy(
        a: EditorState,
        b: EditorState,
        policy: Utf16DiffPolicy,
    ) -> Result<Self, EditError> {
        let chunks = Utf16Chunk::build_with_policy(a.text(), b.text(), &policy)?;
        Ok(Self::from_chunks(a, b, policy, chunks.into()))
    }

    pub(super) fn from_chunks(
        a: EditorState,
        b: EditorState,
        policy: Utf16DiffPolicy,
        chunks: Arc<[Utf16Chunk]>,
    ) -> Self {
        Self {
            states: [a, b],
            chunks,
            declared_gaps: policy.diff_override.is_some(),
            policy,
            paint: Default::default(),
            collapsed: Default::default(),
            snapshot: Arc::new(()),
            revert_controls: Utf16RevertControls::default(),
        }
    }

    /// Replace the diff settings for future edit windows, without rebuilding chunks.
    pub fn reconfigure_diff(&mut self, policy: Utf16DiffPolicy) {
        self.policy = policy;
    }

    /// Set only supplied flags. This does not rebuild chunks or controls.
    pub fn reconfigure_paint(&mut self, highlight: Option<bool>, gutter: Option<bool>) {
        for options in &mut self.paint {
            options.highlight = highlight.unwrap_or(options.highlight);
            options.gutter = gutter.unwrap_or(options.gutter);
        }
    }

    pub fn pane_paint(
        &self,
        side: Side,
        viewport: Range<usize>,
    ) -> Result<Utf16MergePanePaint, EditError> {
        let options = self.paint[usize::from(side == Side::B)];
        self.plan_pane_paint(side, viewport, options.highlight, options.gutter)
    }

    /// Start with unchanged lines collapsed in both panes. Drop ranges
    /// that touch an initial changed chunk, as in Merge 6.13.0. The native
    /// minimum of one line also applies when `collapse.min_size` is zero.
    pub fn new_with_collapse(
        a: EditorState,
        b: EditorState,
        config: DiffConfig,
        collapse: CollapseConfig,
    ) -> Self {
        let mut session = Self::new(a, b, config);
        session.initialize_collapse(collapse);
        session
    }
    pub(super) fn initialize_collapse(&mut self, collapse: CollapseConfig) {
        self.reconfigure_collapse(Some(collapse));
        for (side, ranges) in [Side::A, Side::B].into_iter().zip(&mut self.collapsed) {
            ranges.prune(&self.chunks, side);
        }
    }

    /// The current state of this side. Clone the state to retain this snapshot.
    pub fn state(&self, side: Side) -> &EditorState {
        &self.states[usize::from(side == Side::B)]
    }

    /// The current chunks for both states, in document order.
    pub fn chunks(&self) -> &[Utf16Chunk] {
        &self.chunks
    }

    /// Iterate over hidden ranges in order of start in this pane's UTF-16
    /// coordinates. A new range starts at the first hidden stored line and
    /// ends at the content end of the last one. Edits include insertions at
    /// both ends and can leave partial lines, overlapping ranges or points.
    /// These ranges do not change layout or restrict edits or selections.
    pub fn collapsed_ranges(&self, side: Side) -> impl Iterator<Item = Range<usize>> + '_ {
        self.collapsed[usize::from(side == Side::B)].ranges()
    }

    /// Replace the collapse setting and rebuild the ranges, even when the
    /// setting is unchanged. `None` clears both panes. This does not change
    /// the states or chunks. Unlike initial installation, a reset does not
    /// prune against the current chunks. With zero margin it can hide the
    /// last changed line at unterminated EOF until the next chunk update.
    pub fn reconfigure_collapse(&mut self, config: Option<CollapseConfig>) {
        self.collapsed = [Side::A, Side::B].map(|side| {
            config.map_or_else(CollapsedRanges::default, |options| {
                CollapsedRanges::new(self.state(side).text(), &self.chunks, side, options)
            })
        });
    }

    /// Expand all hidden ranges starting at `unit_start` on `side`, and those
    /// at the corresponding start in the peer pane. A chunk starting exactly
    /// there does not contribute to the peer offset. Return `false` if no
    /// range starts there on `side`. Neither editor state changes.
    pub fn expand(&mut self, side: Side, unit_start: usize) -> bool {
        let i = usize::from(side == Side::B);
        if !self.collapsed[i].expand(unit_start) {
            return false;
        }
        if let Some(at) = self.peer_anchor(side, unit_start) {
            self.collapsed[1 - i].expand(at);
        }
        true
    }

    pub(super) fn peer_anchor(&self, side: Side, unit_start: usize) -> Option<usize> {
        let prior = self
            .chunks
            .partition_point(|chunk| chunk.range(side).start < unit_start);
        let (ours, peer) = prior.checked_sub(1).map_or((0, 0), |j| {
            let chunk = &self.chunks[j];
            (chunk.range(side).end, chunk.range(side.other()).end)
        });
        if unit_start >= ours {
            peer.checked_add(unit_start - ours)
        } else {
            peer.checked_sub(ours - unit_start)
        }
    }

    /// Plan a move to the next changed chunk on this side, wrapping at the end.
    /// Dispatch the plan's spec to the same side to run state hooks.
    pub fn go_to_next_chunk(&self, side: Side) -> Result<Option<TransactionPlan>, EditError> {
        move_by_chunk(self.state(side), &self.chunks, side, true)
    }

    /// Plan a move to the previous changed chunk on this side, wrapping at the start.
    /// Dispatch the plan's spec to the same side to run state hooks.
    pub fn go_to_previous_chunk(&self, side: Side) -> Result<Option<TransactionPlan>, EditError> {
        move_by_chunk(self.state(side), &self.chunks, side, false)
    }

    /// Resolve the specs as one transaction, run the state's hooks, and publish
    /// the accepted step. Only the accepted changes enter the chunk update.
    pub fn dispatch(
        &mut self,
        side: Side,
        specs: &[TransactionSpec<'_>],
    ) -> Result<TransactionStep, EditError> {
        let step = TransactionStep::apply(self.state(side).prepare_transaction(specs)?)?;
        self.dispatch_batch(side, [&step])?;
        Ok(step)
    }

    /// Publish an ordered batch of already accepted steps for one side, without
    /// running their hooks again. Each step must start at the exact snapshot
    /// left by the preceding step, or the current state for the first step.
    /// Map hidden ranges through each accepted step. Compose the changes to
    /// update chunks once, then drop ranges in both panes that touch the new
    /// chunks. The peer editor state is not changed. An empty batch or an
    /// error leaves the session unchanged, but does not undo any hooks run
    /// during acceptance.
    pub fn dispatch_batch<'a>(
        &mut self,
        side: Side,
        steps: impl IntoIterator<Item = &'a TransactionStep>,
    ) -> Result<(), EditError> {
        let i = usize::from(side == Side::B);
        let start = self.state(side);
        let mut target = start;
        let mut changes = ChangeSet::of(start.text().len(), [])?;
        let mut collapsed = self.collapsed.clone();
        for step in steps {
            if !target.same_snapshot(step.start()) {
                return Err(EditError::MismatchedSnapshot);
            }
            changes = changes.compose(step.changes())?;
            // A step can map a range to a point. The next step then tracks
            // that point differently, even if both edits cancel in the diff.
            collapsed[i].map(step.changes())?;
            for at in step
                .transaction()
                .effects
                .iter()
                .filter_map(|e| e.get(super::uncollapse_unchanged_utf16()))
            {
                collapsed[i].expand(*at);
            }
            target = &step.transaction().state;
        }
        if target.same_snapshot(start) {
            return Ok(());
        }
        let mut chunks = self.chunks.clone();
        let mut declared_gaps = self.declared_gaps;
        if !changes.is_empty() {
            let mut docs = self.states.each_ref().map(EditorState::text);
            docs[i] = target.text();
            chunks = Utf16Chunk::update_docs(
                &self.chunks,
                docs,
                side,
                start.text(),
                &changes,
                &self.policy,
                if self.declared_gaps || self.policy.diff_override.is_some() {
                    super::utf16_chunk::GapCheck::Declared
                } else {
                    super::utf16_chunk::GapCheck::Exact
                },
            )?
            .into();
            declared_gaps |= self.policy.diff_override.is_some();
            collapsed[i].prune(&chunks, side);
            collapsed[1 - i].prune(&chunks, side.other());
        }
        self.states[i] = target.clone();
        self.chunks = chunks;
        self.collapsed = collapsed;
        self.declared_gaps = declared_gaps;
        self.snapshot = Arc::new(());
        Ok(())
    }

    /// Bind a current chunk index to a destination and to both current states.
    /// Return [`EditError::InvalidRange`] if the chunk index does not exist.
    pub fn revert_action(
        &self,
        index: usize,
        destination: Side,
    ) -> Result<Utf16MergeRevert, EditError> {
        self.chunks.get(index).ok_or(EditError::InvalidRange)?;
        Ok(Utf16MergeRevert {
            snapshot: self.snapshot.clone(),
            index,
            destination,
        })
    }

    /// Copy the chunk into the destination using its normal transaction filters
    /// and the `revert` user event. The returned step can have no changes if a
    /// filter rejects the edit. Return [`EditError::MismatchedSnapshot`] before
    /// running hooks if the action is from another session or predates any
    /// published transaction on either side, even a selection-only edit.
    pub fn revert(&mut self, action: &Utf16MergeRevert) -> Result<TransactionStep, EditError> {
        if !Arc::ptr_eq(&action.snapshot, &self.snapshot) {
            return Err(EditError::MismatchedSnapshot);
        }
        let [a, b] = &self.states;
        let changes = self.chunks[action.index].revert_changes(a, b, action.destination)?;
        self.dispatch(
            action.destination,
            &[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                user_event: Some("revert"),
                ..TransactionSpec::default()
            }],
        )
    }
}
