use std::{
    collections::HashSet,
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    Assoc, ConfigurationError, EditError, MapMode, RangeSetUpdate, Transaction,
    utf16::{
        Change, ChangeSet, EditorState, Extension, RangeSet, StateEffect, StateEffectType,
        StateField, StateUpdate, Text, TransactionPlan, UnitRange,
    },
};
use codemirror_view::view::utf16::decorations::{Decoration, ReplaceSpec};

use super::{
    CollapseConfig, DiffConfig, Side, Utf16Chunk, Utf16DiffPolicy,
    projection::build_collapsed_ranges_by,
};

/// Options for a lossless unified editor. `None` represents an omitted or
/// null boolean. It enables controls, gutters, and both kinds of highlight,
/// but does not enable inline diffs. The deletion syntax limit (3,000 units)
/// and gap limit are fixed by the 6.13.0 runtime.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Utf16UnifiedMergeConfig {
    pub diff: DiffConfig,
    pub collapse: Option<CollapseConfig>,
    pub merge_controls: Option<bool>,
    pub gutter: Option<bool>,
    pub highlight_changes: Option<bool>,
    pub syntax_highlight_deletions: Option<bool>,
    pub allow_inline_diffs: Option<bool>,
}

impl Utf16UnifiedMergeConfig {
    /// Install the pin's string form of `original`. Split at LF or CRLF,
    /// independent of the draft line separator. Keep lone CR and surrogates.
    pub fn install_from_units(self, original: &[u16]) -> Result<Extension, EditError> {
        Ok(configured_unified_merge_utf16(
            original_text(original)?,
            self,
        ))
    }
}

pub(super) fn original_text(original: &[u16]) -> Result<Text, EditError> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (at, &unit) in original.iter().enumerate() {
        if unit == 10 {
            let line = &original[start..at];
            lines.push(line.strip_suffix(&[13]).unwrap_or(line));
            start = at + 1;
        }
    }
    lines.push(&original[start..]);
    Text::from_lines(&lines)
}

/// A snapshot of the original document, chunks, and collapsed ranges for a
/// lossless unified editor. The editor document is side B.
/// When a transaction has several original effects, the chunks can describe
/// a different original than the stored text.
#[derive(Clone, Debug)]
pub struct Utf16UnifiedMerge {
    fields: Arc<UnifiedFields>,
    chunks: Arc<[Utf16Chunk]>,
}

/// The stock chunk field and originalDoc are independent. A raw record may
/// be inspectable without describing positions in the current documents.
#[derive(Clone, Debug)]
pub(super) struct UnifiedFields {
    pub(super) installation: Arc<()>,
    pub(super) original: Arc<Text>,
    pub(super) public_chunks: super::stock::ChunkArray,
    descriptors: Option<Arc<[Utf16Chunk]>>,
    checked_geometry: bool,
    stock: bool,
    mixed_original: bool,
    policy: Utf16DiffPolicy,
    config: Utf16UnifiedMergeConfig,
    collapsed: Arc<CollapsedRanges>,
}

impl Utf16UnifiedMerge {
    pub fn config(&self) -> Utf16UnifiedMergeConfig {
        self.fields.config
    }

    pub(super) fn installation(&self) -> &Arc<()> {
        &self.fields.installation
    }

    pub(super) fn shared_chunks(&self) -> &Arc<[Utf16Chunk]> {
        &self.chunks
    }

    pub fn original(&self) -> &Text {
        &self.fields.original
    }

    pub fn chunks(&self) -> &[Utf16Chunk] {
        &self.chunks
    }

    /// Hidden ranges in the editor document, in UTF-16 units. An initial range
    /// ends before the last hidden line's stored break. Edits map both ends
    /// inclusively and can leave a partial line or a zero-width range. An
    /// edit that strictly covers a whole range-set chunk drops its ranges.
    /// When a changed merge chunk touches a range, all ranges at its start
    /// are dropped. These ranges do not restrict edits or selections.
    pub fn collapsed_ranges(&self) -> &[Range<usize>] {
        &self.fields.collapsed.ranges
    }

    /// Expand all ranges that start at `unit_start` in the resulting editor
    /// document. Do nothing if no range starts there. This effect does not
    /// change either document or the selection.
    pub fn expand_effect(unit_start: usize) -> StateEffect {
        EXPAND_UNCHANGED.of(unit_start)
    }
}

impl UnifiedFields {
    fn gap_check(&self) -> super::utf16_chunk::GapCheck {
        use super::utf16_chunk::GapCheck::*;
        if self.mixed_original {
            MixedOriginal
        } else if self.policy.diff_override.is_some() {
            Declared
        } else {
            Exact
        }
    }

    fn update(&self, update: &StateUpdate<'_>) -> Result<Self, ConfigurationError> {
        let mut next = self.clone();
        let mut edits = update
            .transaction()
            .effects
            .iter()
            .filter_map(|e| e.get(&ORIGINAL_EDIT));
        if let Some(first) = edits.next() {
            let last = edits.next_back().unwrap_or(first);
            if [first, last].iter().any(|e| {
                e.before.as_ref().is_some_and(|(installation, d)| {
                    !Arc::ptr_eq(installation, &self.installation)
                        || !Arc::ptr_eq(d, &self.original)
                })
            }) {
                return Err(ConfigurationError::InvalidFieldData);
            }
            next.original = last.after.clone();
            next.update_side(
                [&first.after, update.start().text()],
                Side::A,
                &self.original,
                &first.changes,
                if first.before.is_none() {
                    super::utf16_chunk::GapCheck::SuppliedOriginal
                } else {
                    self.gap_check()
                },
            )?;
            if !self.stock
                && last.before.is_none()
                && next
                    .descriptors
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .any(|ch| {
                        ch.end(Side::A) > last.after.len()
                            || ch.absolute_changes().any(|c| c.a.end > last.after.len())
                    })
            {
                return Err(ConfigurationError::InvalidFieldData);
            }
            next.mixed_original |=
                !Arc::ptr_eq(&first.after, &last.after) || first.before.is_none();
        }
        let changes = &update.transaction().changes;
        if !changes.is_empty() {
            let original = next.original.clone();
            next.update_side(
                [&original, update.state().text()],
                Side::B,
                update.start().text(),
                changes,
                next.gap_check(),
            )?;
        }
        if self.stock {
            if !Arc::ptr_eq(&self.public_chunks, &next.public_chunks)
                || !Arc::ptr_eq(&self.original, &next.original)
            {
                next.project_records(self, update.state().text());
            }
        } else if let (Some(new), Some(old)) = (&next.descriptors, &self.descriptors)
            && !Arc::ptr_eq(new, old)
        {
            next.public_chunks = super::stock::publish(new, old, &self.public_chunks);
        }
        next.update_collapsed_ranges(update)?;
        Ok(next)
    }

    fn update_side(
        &mut self,
        docs: [&Text; 2],
        side: Side,
        before: &Text,
        changes: &ChangeSet,
        gap_check: super::utf16_chunk::GapCheck,
    ) -> Result<(), ConfigurationError> {
        if changes.is_empty() {
            return Ok(());
        }
        let invalid = |_| ConfigurationError::InvalidFieldData;
        if self.stock {
            self.public_chunks = self
                .policy
                .with_stock_options(|opts| {
                    super::stock::Chunk::update(
                        &self.public_chunks,
                        docs,
                        side,
                        changes.desc(),
                        opts,
                    )
                })
                .map_err(invalid)?;
        } else {
            let chunks = self
                .descriptors
                .as_deref()
                .ok_or(ConfigurationError::InvalidFieldData)?;
            self.descriptors = Some(
                Utf16Chunk::update_docs(
                    chunks,
                    docs,
                    side,
                    before,
                    changes,
                    &self.policy,
                    gap_check,
                )
                .map_err(invalid)?
                .into(),
            );
        }
        Ok(())
    }

    fn project_records(&mut self, previous: &Self, draft: &Text) {
        if !Arc::ptr_eq(&self.public_chunks, &previous.public_chunks) {
            self.descriptors = super::stock::descriptors(
                &self.public_chunks,
                &previous.public_chunks,
                previous.descriptors.as_deref().unwrap_or_default(),
            );
        }
        self.checked_geometry = self
            .descriptors
            .as_deref()
            .is_some_and(|chunks| Utf16Chunk::geometry_fits(chunks, [&self.original, draft]));
    }

    fn update_collapsed_ranges(
        &mut self,
        update: &StateUpdate<'_>,
    ) -> Result<(), ConfigurationError> {
        if self.collapsed.markers.is_empty() {
            return Ok(());
        }
        // Compare with the start state, not the intermediate configuration.
        // A new initializer can replace the chunks even without an edit.
        let chunks_changed = !update.start().field(&UNIFIED)?.is_some_and(|previous| {
            Arc::ptr_eq(&self.public_chunks, &previous.fields.public_chunks)
        });
        let expanded = update
            .transaction()
            .effects
            .iter()
            .filter_map(|effect| effect.get(&EXPAND_UNCHANGED));
        if !chunks_changed && expanded.clone().next().is_none() {
            return Ok(());
        }
        let mut markers = self
            .collapsed
            .markers
            .map_desc(update.changes())
            .map_err(|_| ConfigurationError::InvalidFieldData)?;
        for &at in expanded {
            markers = filter_collapsed(&markers, |start| start != at)?;
        }
        if chunks_changed && !markers.is_empty() {
            let mut touched = HashSet::new();
            for chunk in self.public_chunks.iter() {
                let len = update.state().text().len() as i64;
                if chunk.from_b > len || chunk.to_b < 0 {
                    continue;
                }
                markers.between(
                    chunk.from_b.max(0) as usize,
                    chunk.to_b.min(len) as usize,
                    |marker| {
                        touched.insert(marker.from);
                        true
                    },
                );
            }
            if !touched.is_empty() {
                markers = filter_collapsed(&markers, |start| !touched.contains(&start))?;
            }
        }
        self.collapsed = Arc::new(CollapsedRanges::new(markers));
        Ok(())
    }
}

#[derive(Debug, Default)]
struct CollapsedRanges {
    // Keep the marker layout for later edits. The flat ranges are only a
    // readout for hosts; rebuilding the set from them could regroup markers.
    markers: RangeSet<Decoration>,
    ranges: Vec<Range<usize>>,
}

impl CollapsedRanges {
    fn new(markers: RangeSet<Decoration>) -> Self {
        let ranges = markers.iter(0).map(|m| m.from..m.to).collect();
        Self { markers, ranges }
    }
}

fn filter_collapsed(
    markers: &RangeSet<Decoration>,
    mut keep_start: impl FnMut(usize) -> bool,
) -> Result<RangeSet<Decoration>, ConfigurationError> {
    markers
        .update(RangeSetUpdate {
            filter: Some(&mut |marker| keep_start(marker.from)),
            ..Default::default()
        })
        .map_err(|_| ConfigurationError::InvalidFieldData)
}

/// Public payload for the lossless updateOriginalDoc effect. The planner
/// also binds its payload to the original revision. A direct payload with an
/// empty changeset can replace the stored original without rebuilding chunks.
/// The checked installation requires consistent lengths for nonempty changes.
/// The stock installation uses the description for diff windows, even if its
/// lengths differ from the supplied text. It clips reads to that text.
#[derive(Clone, Debug)]
pub struct Utf16OriginalDocUpdate {
    before: Option<(Arc<()>, Arc<Text>)>,
    after: Arc<Text>,
    changes: ChangeSet,
}

impl Utf16OriginalDocUpdate {
    pub fn new(doc: Text, changes: ChangeSet) -> Self {
        Self::from_shared(Arc::new(doc), changes)
    }
    /// Preserve the identity of a supplied original document.
    pub fn from_shared(doc: Arc<Text>, changes: ChangeSet) -> Self {
        Self {
            before: None,
            after: doc,
            changes,
        }
    }
    pub fn doc(&self) -> &Text {
        &self.after
    }
    pub fn changes(&self) -> &ChangeSet {
        &self.changes
    }
}

/// Shared effect identity for direct and planned original-document updates.
pub fn update_original_doc_utf16() -> &'static StateEffectType<Utf16OriginalDocUpdate> {
    &ORIGINAL_EDIT
}

/// A direct dispatch expands only the receiving pane. A paired widget click
/// also expands the corresponding start on its peer (see `Utf16MergeSession::expand`).
pub fn uncollapse_unchanged_utf16() -> &'static StateEffectType<usize> {
    &EXPAND_UNCHANGED
}

static EXPAND_UNCHANGED: LazyLock<StateEffectType<usize>> = LazyLock::new(|| {
    StateEffectType::with_mapping(|at, changes| {
        changes.map_pos(*at, Assoc::Before, MapMode::Simple)
    })
});
static ORIGINAL_EDIT: LazyLock<StateEffectType<Utf16OriginalDocUpdate>> =
    LazyLock::new(StateEffectType::new);
// Memoize the descriptor snapshot in the editor field. Repeated reads of a
// retained state must return the same handles, not freshly wrapped geometry.
#[derive(Clone)]
struct Publication {
    fields: Arc<UnifiedFields>,
    descriptors: Option<Arc<Utf16UnifiedMerge>>,
}

impl From<UnifiedFields> for Publication {
    fn from(fields: UnifiedFields) -> Self {
        let fields = Arc::new(fields);
        let descriptors = fields.descriptors.as_ref().map(|chunks| {
            Arc::new(Utf16UnifiedMerge {
                fields: fields.clone(),
                chunks: chunks.clone(),
            })
        });
        Self {
            fields,
            descriptors,
        }
    }
}

static UNIFIED: LazyLock<StateField<Publication>> = LazyLock::new(|| {
    StateField::new(
        |_| Err(ConfigurationError::MissingField),
        |previous: &Publication, update| previous.fields.update(update).map(Into::into),
    )
});

/// Install headless unified merge state without collapsed ranges. Chunks
/// track accepted changes to the original first and the editor second.
/// This extension does not install a renderer or controls.
pub fn unified_merge_view_utf16(original: Text, config: DiffConfig) -> Extension {
    configured_unified_merge_utf16(
        original,
        Utf16UnifiedMergeConfig {
            diff: config,
            ..Default::default()
        },
    )
}

/// Install lossless unified merge state with unchanged lines collapsed.
/// Accepted edits can remove collapsed ranges but do not add them back.
/// Reusing this extension preserves its state. A new extension rebuilds the
/// ranges, then drops any that touch a changed chunk in the reconfiguration
/// transaction. Initial installation in a new editor does not prune them.
/// This extension does not install widgets or change the editor's layout.
pub fn unified_merge_view_utf16_with_collapse(
    original: Text,
    config: DiffConfig,
    collapse: CollapseConfig,
) -> Extension {
    configured_unified_merge_utf16(
        original,
        Utf16UnifiedMergeConfig {
            diff: config,
            collapse: Some(collapse),
            ..Default::default()
        },
    )
}

/// Install unified state and presentation options. Use
/// [`super::Utf16UnifiedWidgets`] to maintain the mounted deletion widgets.
/// Disabling controls does not disable the accept and reject commands.
pub fn configured_unified_merge_utf16(
    original: Text,
    config: Utf16UnifiedMergeConfig,
) -> Extension {
    unified_merge_with_diff_policy_utf16(original, config, config.diff.into())
}

/// Install a checked diff callback or advisory deadline for both original and draft edits.
/// The policy's search limit replaces `config.diff`.
pub fn unified_merge_with_diff_policy_utf16(
    original: impl Into<Arc<Text>>,
    config: Utf16UnifiedMergeConfig,
    policy: Utf16DiffPolicy,
) -> Extension {
    install(original.into(), config, policy, false)
}

pub(super) fn install(
    original: Arc<Text>,
    mut config: Utf16UnifiedMergeConfig,
    policy: Utf16DiffPolicy,
    stock: bool,
) -> Extension {
    config.diff = policy.search;
    UNIFIED
        .init(move |state| {
            let doc = state.text();
            let invalid = |_| ConfigurationError::InvalidFieldData;
            let (public_chunks, descriptors) = if stock {
                let records = policy
                    .with_stock_options(|opts| super::stock::Chunk::build(&original, doc, opts))
                    .map_err(invalid)?;
                let layout = super::stock::descriptors(&records, &[], &[]);
                (records, layout)
            } else {
                let chunks =
                    Utf16Chunk::build_with_policy(&original, doc, &policy).map_err(invalid)?;
                (
                    super::stock::publish(&chunks, &[], &[]),
                    Some(chunks.into()),
                )
            };
            let collapsed = if let Some(options) = config.collapse {
                let line_at =
                    |at: usize| doc.line_at(at.min(doc.len())).expect("merge line").number;
                let marker = Decoration::replace(
                    None,
                    ReplaceSpec {
                        block: true,
                        ..Default::default()
                    },
                );
                let ranges = build_collapsed_ranges_by(
                    public_chunks
                        .iter()
                        .map(|ch| ch.from_b.max(0) as usize..ch.to_b.max(0) as usize),
                    options,
                    |start, next| {
                        line_at(start)..next.map_or_else(|| doc.line_count() + 1, line_at)
                    },
                    |line| doc.line(line).expect("merge line").range,
                );
                let markers = RangeSet::of(
                    ranges
                        .into_iter()
                        .map(|r| UnitRange::new(r.start, r.end, marker.clone()))
                        .collect(),
                    false,
                )
                .map_err(|_| ConfigurationError::InvalidFieldData)?;
                Arc::new(CollapsedRanges::new(markers))
            } else {
                Arc::default()
            };
            Ok(UnifiedFields {
                installation: Arc::new(()),
                original: original.clone(),
                checked_geometry: !stock
                    || descriptors
                        .as_deref()
                        .is_some_and(|chunks| Utf16Chunk::geometry_fits(chunks, [&original, doc])),
                public_chunks,
                descriptors,
                stock,
                mixed_original: false,
                policy: policy.clone(),
                config,
                collapsed,
            }
            .into())
        })
        .into()
}

/// Read the lossless unified merge snapshot, or `None` if not installed.
/// A stock installation returns `InvalidFieldData` when its public chunk
/// records are not geometry for the current documents. Stock field queries
/// still work in that state.
pub fn unified_merge_state_utf16(
    state: &EditorState,
) -> Result<Option<Arc<Utf16UnifiedMerge>>, ConfigurationError> {
    state
        .field(&UNIFIED)?
        .map(|p| {
            if !p.fields.checked_geometry {
                return Err(ConfigurationError::InvalidFieldData);
            }
            p.descriptors
                .clone()
                .ok_or(ConfigurationError::InvalidFieldData)
        })
        .transpose()
}

pub(super) fn fields(
    state: &EditorState,
) -> Result<Option<Arc<UnifiedFields>>, ConfigurationError> {
    Ok(state.field(&UNIFIED)?.map(|p| p.fields.clone()))
}

// A widget may keep its captured body when originalDoc changes independently.
// This path supplies descriptors, not permission to slice the live original.
pub(super) fn descriptor_state(
    state: &EditorState,
) -> Result<Option<Arc<Utf16UnifiedMerge>>, ConfigurationError> {
    state
        .field(&UNIFIED)?
        .map(|p| {
            p.descriptors
                .clone()
                .ok_or(ConfigurationError::InvalidFieldData)
        })
        .transpose()
}

/// Prepare an effect against the current original. Use the original's own
/// UTF-16 coordinates. If a transaction contains several original effects,
/// the first one updates the original-side chunks. The last one supplies the
/// stored original text, which is also used to update chunks for editor edits.
/// The first and last effects must belong to the current original revision.
pub fn original_doc_change_effect_utf16(
    state: &EditorState,
    changes: ChangeSet,
) -> Result<StateEffect, EditError> {
    let merge = unified_merge_state_utf16(state)?.ok_or(ConfigurationError::MissingField)?;
    let before = merge.fields.original.clone();
    let after = changes.apply(&before)?;
    let after = if changes.is_empty() {
        before.clone()
    } else {
        Arc::new(after)
    };
    Ok(ORIGINAL_EDIT.of(Utf16OriginalDocUpdate {
        before: Some((merge.fields.installation.clone(), before)),
        after,
        changes,
    }))
}

/// Plan acceptance of the chunk containing `position` or the main caret.
/// Change only the original. Prepare `plan.as_spec()` to run state hooks.
pub fn accept_chunk_utf16(
    state: &EditorState,
    position: Option<usize>,
) -> Result<Option<TransactionPlan>, EditError> {
    chunk_action(state, position, Side::A, original_doc_change_effect_utf16)
}

/// Plan rejection of the chunk containing `position` or the main caret.
/// Change only the editor. Prepare `plan.as_spec()` to run state hooks.
pub fn reject_chunk_utf16(
    state: &EditorState,
    position: Option<usize>,
) -> Result<Option<TransactionPlan>, EditError> {
    chunk_action(state, position, Side::B, original_doc_change_effect_utf16)
}

fn chunk_action(
    state: &EditorState,
    position: Option<usize>,
    destination: Side,
    original_effect: fn(&EditorState, ChangeSet) -> Result<StateEffect, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    let Some(merge) = unified_merge_state_utf16(state)? else {
        return Ok(None);
    };
    let at = position.unwrap_or_else(|| state.selection().main().head());
    let Some(chunk) = merge
        .chunks()
        .iter()
        .find(|chunk| (chunk.range(Side::B).start..=chunk.end(Side::B)).contains(&at))
    else {
        return Ok(None);
    };
    let source = chunk.range(destination.other());
    let end = chunk.end(destination.other());
    let dest = chunk.range(destination);
    let (mut units, target_len) = match destination {
        Side::A => (state.slice_doc(source.start..end)?, merge.original().len()),
        Side::B => (
            merge.original().slice_units(source.start..end, &[10])?,
            state.text().len(),
        ),
    };
    if !source.is_empty() && dest.end <= target_len {
        units.extend_from_slice(state.line_break());
    }
    let text = match destination {
        Side::A => Text::from_units(&units)?,
        Side::B => state.to_text(&units)?,
    };
    let changes = ChangeSet::of(
        target_len,
        [Change::new(dest.start..dest.end.min(target_len), text)],
    )?;
    action_plan(state, destination, changes, original_effect).map(Some)
}

pub(super) fn action_plan(
    state: &EditorState,
    destination: Side,
    changes: ChangeSet,
    original_effect: fn(&EditorState, ChangeSet) -> Result<StateEffect, EditError>,
) -> Result<TransactionPlan, EditError> {
    let (mut plan, event) = match destination {
        Side::A => {
            let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), [])?);
            plan.effects.push(original_effect(state, changes)?);
            (plan, "accept")
        }
        Side::B => (TransactionPlan::new(changes), "revert"),
    };
    plan.annotations
        .push(Transaction::user_event_annotation().of(event.to_owned()));
    Ok(plan)
}
