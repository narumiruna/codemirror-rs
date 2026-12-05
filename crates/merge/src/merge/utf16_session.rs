use std::{ops::Range, sync::Arc};

use codemirror_state::{
    EditError,
    utf16::{ChangeSet, EditorState, TransactionChanges, TransactionPlan, TransactionSpec},
};
use codemirror_view::view::utf16::TransactionStep;

use super::{
    CollapseConfig, DiffConfig, Side, Utf16Chunk, revert_controls::Utf16RevertControls,
    utf16_collapse::CollapsedRanges, utf16_navigation::move_by_chunk,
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
    states: [EditorState; 2],
    chunks: Vec<Utf16Chunk>,
    config: DiffConfig,
    collapsed: [CollapsedRanges; 2],
    snapshot: Arc<()>,
    pub(super) revert_controls: Utf16RevertControls,
}

impl Utf16MergeSession {
    /// Start with fresh chunks and no collapsed ranges.
    pub fn new(a: EditorState, b: EditorState, config: DiffConfig) -> Self {
        let chunks = Utf16Chunk::build_with_config(a.text(), b.text(), config);
        Self {
            states: [a, b],
            chunks,
            config,
            collapsed: Default::default(),
            snapshot: Arc::new(()),
            revert_controls: Utf16RevertControls::default(),
        }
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
        session.reconfigure_collapse(Some(collapse));
        for (side, ranges) in [Side::A, Side::B].into_iter().zip(&mut session.collapsed) {
            ranges.prune(&session.chunks, side);
        }
        session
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
        let prior = self
            .chunks
            .partition_point(|chunk| chunk.range(side).start < unit_start);
        let (ours, peer) = prior.checked_sub(1).map_or((0, 0), |j| {
            let chunk = &self.chunks[j];
            (chunk.range(side).end, chunk.range(side.other()).end)
        });
        let peer_start = if unit_start >= ours {
            peer.checked_add(unit_start - ours)
        } else {
            peer.checked_sub(ours - unit_start)
        };
        if let Some(peer_start) = peer_start {
            self.collapsed[1 - i].expand(peer_start);
        }
        true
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
        let mut collapsed = self.collapsed[i].clone();
        for step in steps {
            if !target.same_snapshot(step.start()) {
                return Err(EditError::MismatchedSnapshot);
            }
            changes = changes.compose(step.changes())?;
            // A step can map a range to a point. The next step then tracks
            // that point differently, even if both edits cancel in the diff.
            collapsed.map(step.changes())?;
            target = &step.transaction().state;
        }
        if target.same_snapshot(start) {
            return Ok(());
        }
        let target = target.clone();
        if !changes.is_empty() {
            let mut docs = self.states.each_ref().map(EditorState::text);
            docs[i] = target.text();
            self.chunks = Utf16Chunk::update(
                &self.chunks,
                docs[0],
                docs[1],
                side,
                start.text(),
                &changes,
                self.config,
            )?;
            collapsed.prune(&self.chunks, side);
            self.collapsed[1 - i].prune(&self.chunks, side.other());
        }
        self.collapsed[i] = collapsed;
        self.states[i] = target;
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
