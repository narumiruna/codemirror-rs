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

use super::{CollapseConfig, DiffConfig, Side, Utf16Chunk, projection::build_collapsed_ranges_by};

/// A snapshot of the original document, chunks, and collapsed ranges for a
/// lossless unified editor. The editor document is side B.
/// When a transaction has several original effects, the chunks can describe
/// a different original than the stored text.
#[derive(Clone, Debug)]
pub struct Utf16UnifiedMerge {
    original: Arc<Text>,
    chunks: Arc<[Utf16Chunk]>,
    mixed_original: bool,
    config: DiffConfig,
    collapsed: Arc<CollapsedRanges>,
}

impl Utf16UnifiedMerge {
    pub fn original(&self) -> &Text {
        &self.original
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
        &self.collapsed.ranges
    }

    /// Expand all ranges that start at `unit_start` in the resulting editor
    /// document. Do nothing if no range starts there. This effect does not
    /// change either document or the selection.
    pub fn expand_effect(unit_start: usize) -> StateEffect {
        EXPAND_UNCHANGED.of(unit_start)
    }

    fn update(&self, update: &StateUpdate<'_>) -> Result<Self, ConfigurationError> {
        let mut next = self.clone();
        let invalid = |_| ConfigurationError::InvalidFieldData;
        let mut edits = update
            .transaction()
            .effects
            .iter()
            .filter_map(|e| e.get(&ORIGINAL_EDIT));
        if let Some(first) = edits.next() {
            let last = edits.next_back().unwrap_or(first);
            if !Arc::ptr_eq(&self.original, &first.before)
                || !Arc::ptr_eq(&self.original, &last.before)
            {
                return Err(ConfigurationError::InvalidFieldData);
            }
            next.original = last.after.clone();
            if !first.changes.is_empty() {
                next.chunks = Utf16Chunk::update_docs(
                    &next.chunks,
                    [&first.after, update.start().text()],
                    Side::A,
                    &first.before,
                    &first.changes,
                    self.config,
                    self.mixed_original,
                )
                .map_err(invalid)?
                .into();
            }
            next.mixed_original |= !Arc::ptr_eq(&first.after, &last.after);
        }
        let changes = &update.transaction().changes;
        if !changes.is_empty() {
            next.chunks = Utf16Chunk::update_docs(
                &next.chunks,
                [&next.original, update.state().text()],
                Side::B,
                update.start().text(),
                changes,
                self.config,
                next.mixed_original,
            )
            .map_err(invalid)?
            .into();
        }
        next.update_collapsed_ranges(update)?;
        Ok(next)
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
        let chunks_changed = !update
            .start()
            .field(&UNIFIED)?
            .is_some_and(|previous| Arc::ptr_eq(&self.chunks, &previous.chunks));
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
            for chunk in self.chunks.iter() {
                let range = chunk.range(Side::B);
                markers.between(range.start, range.end, |marker| {
                    touched.insert(marker.from);
                    true
                });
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

struct OriginalEdit {
    before: Arc<Text>,
    after: Arc<Text>,
    changes: ChangeSet,
}

static EXPAND_UNCHANGED: LazyLock<StateEffectType<usize>> = LazyLock::new(|| {
    StateEffectType::with_mapping(|at, changes| {
        changes.map_pos(*at, Assoc::Before, MapMode::Simple)
    })
});
static ORIGINAL_EDIT: LazyLock<StateEffectType<OriginalEdit>> = LazyLock::new(StateEffectType::new);
static UNIFIED: LazyLock<StateField<Utf16UnifiedMerge>> = LazyLock::new(|| {
    StateField::new(
        |_| Err(ConfigurationError::MissingField),
        Utf16UnifiedMerge::update,
    )
});

/// Install headless unified merge state without collapsed ranges. Chunks
/// track accepted changes to the original first and the editor second.
/// This extension does not install a renderer or controls.
pub fn unified_merge_view_utf16(original: Text, config: DiffConfig) -> Extension {
    unified_merge_extension(original, config, None)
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
    unified_merge_extension(original, config, Some(collapse))
}

fn unified_merge_extension(
    original: Text,
    config: DiffConfig,
    collapse: Option<CollapseConfig>,
) -> Extension {
    UNIFIED
        .init(move |state| {
            let doc = state.text();
            let chunks = Utf16Chunk::build_with_config(&original, doc, config);
            let collapsed = if let Some(options) = collapse {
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
                    chunks.iter().map(|chunk| chunk.range(Side::B)),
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
            Ok(Utf16UnifiedMerge {
                original: Arc::new(original.clone()),
                chunks: chunks.into(),
                mixed_original: false,
                config,
                collapsed,
            })
        })
        .into()
}

/// Read the lossless unified merge snapshot, or `None` if not installed.
pub fn unified_merge_state_utf16(
    state: &EditorState,
) -> Result<Option<Arc<Utf16UnifiedMerge>>, ConfigurationError> {
    state.field(&UNIFIED)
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
    let before = merge.original.clone();
    let after = changes.apply(&before)?;
    let after = if changes.is_empty() {
        before.clone()
    } else {
        Arc::new(after)
    };
    Ok(ORIGINAL_EDIT.of(OriginalEdit {
        before,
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
    chunk_action(state, position, Side::A)
}

/// Plan rejection of the chunk containing `position` or the main caret.
/// Change only the editor. Prepare `plan.as_spec()` to run state hooks.
pub fn reject_chunk_utf16(
    state: &EditorState,
    position: Option<usize>,
) -> Result<Option<TransactionPlan>, EditError> {
    chunk_action(state, position, Side::B)
}

fn chunk_action(
    state: &EditorState,
    position: Option<usize>,
    destination: Side,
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
    let (mut plan, event) = match destination {
        Side::A => {
            let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), [])?);
            plan.effects
                .push(original_doc_change_effect_utf16(state, changes)?);
            (plan, "accept")
        }
        Side::B => (TransactionPlan::new(changes), "revert"),
    };
    plan.annotations
        .push(Transaction::user_event_annotation().of(event.to_owned()));
    Ok(Some(plan))
}
