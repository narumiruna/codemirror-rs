use std::{
    borrow::Cow,
    ops::Range,
    sync::{Arc, LazyLock},
    time::Duration,
};

use crate::{
    Change, ChangeDesc, ChangeSet, ConfigurationError, EditError, EditorState, StateEffectType,
    StateField, Transaction,
};

use super::{
    Chunk, CollapseConfig, DiffConfig, DiffOverride, MergeChunks, MergeProjection, SessionDiff,
    Side,
    projection::map_collapsed_range,
    revert_controls::{control_reuse, visible_controls},
    session::EXPAND_UNCHANGED,
    update::boundary,
};

/// Settings for a headless side-by-side merge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MergeViewConfig {
    /// First column in display order. This does not change the document identities.
    pub first: Side,
    /// Destination for revert controls. `None` disables the controls.
    pub revert_to: Option<Side>,
    pub collapse_unchanged: Option<CollapseConfig>,
    pub diff_config: DiffConfig,
}

impl Default for MergeViewConfig {
    fn default() -> Self {
        Self {
            first: Side::A,
            revert_to: None,
            collapse_unchanged: None,
            diff_config: DiffConfig::default(),
        }
    }
}

/// A revert button in the current merge snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevertControl {
    /// Index in the current chunk list. Read the controls again after an edit.
    pub chunk: usize,
    /// Destination of the copy. The other side is the source.
    pub destination: Side,
    /// UTF-8 byte positions at the start of the chunk in A and B.
    pub positions: [usize; 2],
}

/// A visible revert control and its host-measured placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasuredRevertControl {
    pub control: RevertControl,
    /// The top of the chunk's block relative to document A.
    pub top: f64,
    /// The destination is the first column in display order.
    pub points_left: bool,
}

/// A visible control and its reuse information for the host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RevertControlUpdate {
    /// The current placement and action data, even when the host reuses a control.
    pub measured: MeasuredRevertControl,
    /// Index in the previous successful update's returned list, not a chunk index.
    /// `None` means the host must create a control.
    pub previous: Option<usize>,
}

/// Tracks which revert controls a host displayed on its last refresh.
/// Keep one instance per mounted view. Start with a default value on remount.
#[derive(Debug, Default)]
pub struct MergeRevertControlState {
    generation: Option<Arc<()>>,
    previous_chunks: Vec<usize>,
}

impl MergeRevertControlState {
    /// Return the full list of visible controls in chunk order. Reuse controls
    /// by current chunk index, not by chunk identity or byte position. Remove
    /// any previous control not referenced by the result.
    /// A change in orientation or destination resets reuse, even if the
    /// settings change back before the next update.
    ///
    /// The viewport and measurement rules are the same as in
    /// [`MergeView::plan_revert_controls`]. `None` leaves this state unchanged.
    pub fn update(
        &mut self,
        view: &MergeView,
        viewports: [Range<usize>; 2],
        line_top: impl FnMut(usize) -> Option<f64>,
    ) -> Option<Vec<RevertControlUpdate>> {
        let plan = view.plan_revert_controls(viewports, line_top)?;
        if self
            .generation
            .as_ref()
            .is_none_or(|generation| !Arc::ptr_eq(generation, &view.revert_generation))
        {
            self.generation = Some(view.revert_generation.clone());
            self.previous_chunks.clear();
        }
        let updates: Vec<_> = {
            let mut reuse = control_reuse(self.previous_chunks.iter().copied());
            plan.into_iter()
                .map(|measured| RevertControlUpdate {
                    previous: reuse(measured.control.chunk),
                    measured,
                })
                .collect()
        };
        self.previous_chunks.clear();
        self.previous_chunks
            .extend(updates.iter().map(|update| update.measured.control.chunk));
        Some(updates)
    }
}

/// Two editable states with shared chunks and a fixed-height projection.
///
/// Use `dispatch` to edit either side. The host supplies viewport measurements
/// and rendering. There is no built-in undo history. Hidden lines do not block
/// direct transactions, as in upstream.
#[derive(Clone, Debug)]
pub struct MergeView {
    a: EditorState,
    b: EditorState,
    chunks: Arc<[Chunk]>,
    projection: MergeProjection,
    config: MergeViewConfig,
    diff: SessionDiff,
    revert_generation: Arc<()>,
}

impl MergeView {
    /// Use two editor states with any desired extensions already installed.
    pub fn new(a: EditorState, b: EditorState, config: MergeViewConfig) -> Result<Self, EditError> {
        Self::with_diff(a, b, config, SessionDiff::default())
    }

    /// Use an advisory time limit for the initial diff and each rebuilt window.
    /// A zero duration disables the timeout.
    pub fn new_with_timeout(
        a: EditorState,
        b: EditorState,
        config: MergeViewConfig,
        timeout: Duration,
    ) -> Result<Self, EditError> {
        Self::with_diff(
            a,
            b,
            config,
            SessionDiff {
                timeout,
                ..SessionDiff::default()
            },
        )
    }

    /// Use the checked override for the initial chunks and subsequent edits.
    /// Invalid ranges return [`ConfigurationError::InvalidFieldData`] wrapped in
    /// [`EditError::Configuration`].
    pub fn new_with_override(
        a: EditorState,
        b: EditorState,
        config: MergeViewConfig,
        diff_override: DiffOverride,
    ) -> Result<Self, EditError> {
        Self::with_diff(
            a,
            b,
            config,
            SessionDiff {
                diff_override: Some(diff_override),
                ..SessionDiff::default()
            },
        )
    }

    fn with_diff(
        mut a: EditorState,
        mut b: EditorState,
        config: MergeViewConfig,
        diff: SessionDiff,
    ) -> Result<Self, EditError> {
        let chunks = Chunk::build_for_session(a.text(), b.text(), config.diff_config, &diff)?;
        sync_chunks(&mut a, &chunks, Side::A)?;
        sync_chunks(&mut b, &chunks, Side::B)?;
        let projection =
            MergeProjection::new(a.text(), b.text(), &chunks, config.collapse_unchanged);
        Ok(Self {
            a,
            b,
            chunks,
            projection,
            config,
            diff,
            revert_generation: Arc::new(()),
        })
    }

    pub fn state(&self, side: Side) -> &EditorState {
        match side {
            Side::A => &self.a,
            Side::B => &self.b,
        }
    }

    pub fn chunks(&self) -> &[Chunk] {
        &self.chunks
    }

    pub fn projection(&self) -> &MergeProjection {
        &self.projection
    }

    pub fn config(&self) -> MergeViewConfig {
        self.config
    }

    /// Apply settings. A changed collapse setting rebuilds the hidden ranges.
    /// A changed orientation or revert destination resets revert control reuse.
    /// A changed diff setting takes effect on the next document edit when no
    /// override is active. Use [`Self::reconfigure_collapse`] to replace an equal
    /// collapse setting.
    pub fn reconfigure(&mut self, config: MergeViewConfig) {
        if self.config.first != config.first || self.config.revert_to != config.revert_to {
            self.revert_generation = Arc::new(());
        }
        if self.config.collapse_unchanged != config.collapse_unchanged {
            self.reconfigure_collapse(config.collapse_unchanged);
        }
        self.config = config;
    }

    /// Replace the override without changing the states, chunks, or projection.
    /// On the next accepted document edit, use this override for the rebuilt
    /// windows. `None` restores the configured native diff.
    pub fn reconfigure_diff_override(&mut self, diff_override: Option<DiffOverride>) {
        self.diff.diff_override = diff_override;
    }

    /// Set the advisory timeout for rebuilt windows on later edits. This does
    /// not rebuild existing chunks, and an installed override ignores it.
    pub fn reconfigure_diff_timeout(&mut self, timeout: Duration) {
        self.diff.timeout = timeout;
    }

    /// Replace the collapse setting and rebuild the hidden ranges, even when
    /// the new setting equals the old one. This discards prior expansions but
    /// preserves both editor states and the current chunks.
    /// With zero margin, a reset can hide unchanged lines immediately after a
    /// chunk. With a minimum size of one, it can also hide the final changed
    /// line of an unterminated document. The next document edit drops a range
    /// if it touches a changed chunk.
    pub fn reconfigure_collapse(&mut self, config: Option<CollapseConfig>) {
        self.projection.reset_collapse(config);
        self.config.collapse_unchanged = config;
    }

    /// Expand all hidden ranges at the current byte start and all ranges
    /// at the corresponding start in the other pane. A chunk that starts
    /// at this byte does not contribute to the peer offset. To expand only
    /// one pane in a transaction, use [`super::UnifiedMerge::expand_effect`].
    pub fn expand(&mut self, side: Side, byte_start: usize) -> bool {
        self.projection.expand(side, byte_start)
    }

    pub fn dispatch(&mut self, side: Side, transaction: Transaction) -> Result<(), EditError> {
        self.dispatch_batch(side, [transaction])
    }

    /// Apply transactions for one side in order. Each transaction uses the state
    /// left by the previous one. Map collapsed ranges through each accepted
    /// edit, then apply expansion effects from that transaction to the target
    /// pane only. Update chunks once from the combined changes, starting with
    /// 1,000 UTF-16 units of context around each edit. Prune hidden ranges
    /// against those final chunks. An error leaves both states, chunks, and
    /// projection unchanged.
    pub fn dispatch_batch(
        &mut self,
        side: Side,
        transactions: impl IntoIterator<Item = Transaction>,
    ) -> Result<(), EditError> {
        let mut target = self.state(side).clone();
        let mut changes: Option<ChangeDesc> = None;
        let previous_ranges = self.projection.collapsed_ranges(side);
        let mut collapsed = Cow::Borrowed(previous_ranges);
        for transaction in transactions {
            let length = target.text().len();
            let transaction = target.filter_transaction(transaction)?;
            let mut expanded = Vec::new();
            if !collapsed.is_empty() {
                expanded.extend(
                    transaction
                        .effects()
                        .iter()
                        .filter_map(|effect| effect.get(&EXPAND_UNCHANGED).copied()),
                );
            }
            if let Some(edit) = target.apply_resolved(transaction)? {
                let next = edit.forward.desc(length)?;
                if !collapsed.is_empty() {
                    // Only a zero-width replacement tracks the character before
                    // its start. An intermediate edit can change its width.
                    collapsed.to_mut().retain_mut(|range| {
                        if let Some(mapped) = map_collapsed_range(target.text(), range, Some(&next))
                        {
                            *range = mapped;
                            true
                        } else {
                            false
                        }
                    });
                }
                changes = Some(match changes {
                    Some(previous) => previous.compose(&next)?,
                    None => next,
                });
            }
            if !expanded.is_empty() {
                collapsed
                    .to_mut()
                    .retain(|range| !expanded.contains(&range.start));
            }
        }
        let mut peer = self.state(side.other()).clone();
        let docs = match side {
            Side::A => (target.text(), peer.text()),
            Side::B => (peer.text(), target.text()),
        };
        let chunks = if let Some(changes) = changes.filter(|changes| !changes.is_empty()) {
            Chunk::update_for_session(
                &self.chunks,
                docs,
                side,
                self.state(side).text(),
                &changes,
                self.config.diff_config,
                &self.diff,
            )?
        } else {
            self.chunks.clone()
        };
        let chunks_changed = !Arc::ptr_eq(&self.chunks, &chunks);
        let ranges_changed = matches!(&collapsed, Cow::Owned(ranges) if ranges != previous_ranges);
        let projection = (chunks_changed || ranges_changed).then(|| {
            self.projection
                .update(docs, &chunks, side, &collapsed, chunks_changed)
        });
        sync_chunks(&mut target, &chunks, side)?;
        sync_chunks(&mut peer, &chunks, side.other())?;
        (self.a, self.b) = match side {
            Side::A => (target, peer),
            Side::B => (peer, target),
        };
        self.chunks = chunks;
        if let Some(projection) = projection {
            self.projection = projection;
        }
        Ok(())
    }

    /// List one control per chunk when enabled, independent of the viewport.
    pub fn revert_controls(&self) -> impl Iterator<Item = RevertControl> + '_ {
        self.config.revert_to.into_iter().flat_map(|destination| {
            self.chunks
                .iter()
                .enumerate()
                .map(move |(index, chunk)| RevertControl {
                    chunk: index,
                    destination,
                    positions: [chunk.range(Side::A).start, chunk.range(Side::B).start],
                })
        })
    }

    /// Plan controls whose chunk starts are visible in both panes. Supply
    /// viewport endpoints in UTF-8 bytes in A, B order, with both ends inclusive.
    /// Endpoints must be in bounds and must not split a character or CRLF.
    /// `line_top` measures the block at the given byte position in A, relative
    /// to document A, after applying alignment spacers. Display order does not
    /// change the measured pane. Read a new plan after edits or layout changes.
    /// Use [`MergeRevertControlState`] to also track reuse between plans.
    ///
    /// Return `None` for an invalid viewport or missing or non-finite top.
    /// The plan does not edit either state or limit programmatic reverts.
    pub fn plan_revert_controls(
        &self,
        viewports: [Range<usize>; 2],
        mut line_top: impl FnMut(usize) -> Option<f64>,
    ) -> Option<Vec<MeasuredRevertControl>> {
        for (side, viewport) in [Side::A, Side::B].into_iter().zip(&viewports) {
            let text = self.state(side).text().as_str();
            if viewport.start > viewport.end
                || !boundary(text, viewport.start)
                || !boundary(text, viewport.end)
            {
                return None;
            }
        }
        visible_controls(viewports, self.revert_controls(), |control| {
            control.positions
        })
        .map(|control| {
            let top = line_top(control.positions[0]).filter(|top| top.is_finite())?;
            Some(MeasuredRevertControl {
                control,
                top,
                points_left: self.config.first == control.destination,
            })
        })
        .collect()
    }

    /// Activate the revert control for the current chunk index. Return `false`
    /// if no such control exists. The edit is scoped to the destination's
    /// byte length before its filters run. The filters can reject the edit.
    pub fn revert(&mut self, index: usize) -> Result<bool, EditError> {
        let (Some(destination), Some(chunk)) = (self.config.revert_to, self.chunks.get(index))
        else {
            return Ok(false);
        };
        let source = destination.other();
        let insert = self
            .state(source)
            .text()
            .slice_string(chunk.range(source))
            .ok_or(EditError::InvalidRange)?;
        let (changes, _) = ChangeSet::single(Change::new(chunk.range(destination), insert))?
            .into_scoped(self.state(destination).text().len())?;
        self.dispatch(
            destination,
            Transaction::new(changes).with_user_event("revert"),
        )?;
        Ok(true)
    }
}

static SET_CHUNKS: LazyLock<StateEffectType<MergeChunks>> = LazyLock::new(StateEffectType::new);

static SIDE_BY_SIDE_CHUNKS: LazyLock<StateField<MergeChunks>> = LazyLock::new(|| {
    StateField::new(
        |_| Err(ConfigurationError::MissingField),
        |old, update| {
            Ok(update
                .transaction()
                .effects()
                .iter()
                .find_map(|effect| effect.get(&SET_CHUNKS))
                .unwrap_or(old)
                .clone())
        },
    )
});

pub(super) fn get_chunks(state: &EditorState) -> Result<Option<MergeChunks>, ConfigurationError> {
    Ok(state
        .context()
        .field(&SIDE_BY_SIDE_CHUNKS)?
        .map(|value| (*value).clone()))
}

fn sync_chunks(
    state: &mut EditorState,
    chunks: &Arc<[Chunk]>,
    side: Side,
) -> Result<(), EditError> {
    let value = (chunks.clone(), side);
    let effect = match get_chunks(state)? {
        Some((current, current_side)) if current_side == side && Arc::ptr_eq(&current, chunks) => {
            return Ok(());
        }
        Some(_) => SET_CHUNKS.of(value),
        None => SIDE_BY_SIDE_CHUNKS
            .init(move |_| Ok(value.clone()))
            .append(),
    };
    state.update(
        Transaction::default()
            .with_effects([effect])
            .without_filtering(),
    )
}
