//! Lossless fold state, mapped effects, and serialized endpoints.

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    Assoc, ConfigurationError, MapMode, RangeSetUpdate, RangeValue,
    utf16::{
        ChangeDesc, EditorState, Extension, JsonField, RangeSet, StateEffectType, StateField,
        StateUpdate,
    },
};

pub use crate::fold::Fold;

static FOLD_EFFECT: LazyLock<StateEffectType<Range<usize>>> =
    LazyLock::new(|| StateEffectType::with_mapping(map_range));
static UNFOLD_EFFECT: LazyLock<StateEffectType<Range<usize>>> =
    LazyLock::new(|| StateEffectType::with_mapping(map_range));
static FOLD_STATE: LazyLock<StateField<RangeSet<Fold>>> =
    LazyLock::new(|| StateField::new(|_| Ok(RangeSet::empty()), update_folds));
static EMPTY: LazyLock<Arc<RangeSet<Fold>>> = LazyLock::new(|| Arc::new(RangeSet::empty()));

fn map_range(range: &Range<usize>, changes: &ChangeDesc) -> Option<Range<usize>> {
    let from = changes.map_pos(range.start, Assoc::After, MapMode::Simple)?;
    let to = changes.map_pos(range.end, Assoc::Before, MapMode::Simple)?;
    (from < to).then_some(from..to)
}

/// Queue a fold in the resulting document. Endpoints count UTF-16 units.
/// The installed field rejects empty, reversed, and out-of-bounds ranges.
pub fn fold_effect() -> &'static StateEffectType<Range<usize>> {
    &FOLD_EFFECT
}

/// Remove existing folds whose endpoints match, in result coordinates.
pub fn unfold_effect() -> &'static StateEffectType<Range<usize>> {
    &UNFOLD_EFFECT
}

pub fn fold_state() -> &'static StateField<RangeSet<Fold>> {
    &FOLD_STATE
}

/// Install the lossless fold field. The host can use its ranges to display
/// placeholders. This does not install key bindings or draw widgets.
pub fn code_folding() -> Extension {
    Extension::group([
        Extension::from(fold_state()),
        codemirror_view::view::stock_paint::BasePaint::Fold.extension_utf16(),
    ])
}

/// Get the current folds, including nested ranges. Return an empty set
/// when folding is not installed.
pub fn folded_ranges(state: &EditorState) -> Arc<RangeSet<Fold>> {
    state
        .context()
        .field(fold_state())
        .expect("valid fold field")
        .unwrap_or_else(|| EMPTY.clone())
}

fn update_folds(
    old: &RangeSet<Fold>,
    update: &StateUpdate<'_>,
) -> Result<RangeSet<Fold>, ConfigurationError> {
    let tx = update.transaction();
    let mut set = old.clone();
    if tx.is_user_event("delete") {
        for (old, _) in update.changes().changed_ranges() {
            set = remove_touching(set, old);
        }
    }
    set = set
        .map_desc(update.changes())
        .expect("valid old unit fold ranges");
    let mut pending = Vec::new();
    for effect in &tx.effects {
        if let Some(range) = effect.get(fold_effect()) {
            if range.start >= range.end || range.end > update.state().text().len() {
                return Err(ConfigurationError::InvalidFieldData);
            }
            let mut exists = false;
            set.between(range.start, range.end, |fold| {
                exists = fold.from == range.start && fold.to == range.end;
                !exists
            });
            if !exists {
                pending.push(Fold.range(range.start, range.end));
            }
        } else if let Some(range) = effect.get(unfold_effect()) {
            set = set
                .update(RangeSetUpdate {
                    filter: Some(&mut |fold| fold.from != range.start || fold.to != range.end),
                    filter_range: Some(range.start..=range.end),
                    ..RangeSetUpdate::default()
                })
                .expect("filter only");
        }
    }
    if !pending.is_empty() {
        set = set
            .update(RangeSetUpdate {
                add: pending,
                sort: true,
                ..RangeSetUpdate::default()
            })
            .expect("sorted valid folds");
    }
    if let Some(selection) = tx.explicit_selection() {
        let head = selection.main_head_number()?;
        if head >= 0.0 && head <= update.state().text().len() as f64 {
            // Fold endpoints are integers. These bounds preserve the strict
            // from < head < to test even when a candidate has a fractional head.
            set = remove_touching(set, head.floor() as usize..head.ceil() as usize);
        }
    }
    Ok(set)
}

fn remove_touching(set: RangeSet<Fold>, range: Range<usize>) -> RangeSet<Fold> {
    let overlaps = |from: usize, to: usize| from < range.end && to > range.start;
    let mut found = false;
    set.between(range.start, range.end, |fold| {
        found = overlaps(fold.from, fold.to);
        !found
    });
    if !found {
        return set;
    }
    set.update(RangeSetUpdate {
        filter: Some(&mut |fold| !overlaps(fold.from, fold.to)),
        filter_range: Some(range.start..=range.end),
        ..RangeSetUpdate::default()
    })
    .expect("filter only")
}

/// Encode the current fold boundaries in layer order. Restore only pairs
/// with increasing endpoints inside the restored document.
pub fn fold_json(name: impl Into<String>) -> JsonField {
    fold_state().json(
        name,
        |set, state| {
            let mut endpoints = Vec::with_capacity(set.len() * 2);
            set.between(0, state.text().len(), |fold| {
                endpoints.extend([fold.from, fold.to]);
                true
            });
            serde_json::value::to_raw_value(&endpoints)
                .map_err(|_| ConfigurationError::InvalidFieldData)
        },
        |raw, state| {
            let invalid = ConfigurationError::InvalidFieldData;
            let values: Vec<usize> = serde_json::from_str(raw.get()).map_err(|_| invalid)?;
            let (pairs, extra) = values.as_chunks::<2>();
            if !extra.is_empty() {
                return Err(invalid);
            }
            let limit = state.text().len();
            let ranges = pairs
                .iter()
                .map(|&[from, to]| {
                    (from < to && to <= limit)
                        .then(|| Fold.range(from, to))
                        .ok_or(invalid)
                })
                .collect::<Result<Vec<_>, _>>()?;
            RangeSet::of(ranges, true).map_err(|_| invalid)
        },
    )
}
