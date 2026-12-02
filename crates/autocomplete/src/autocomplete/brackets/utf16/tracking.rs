use std::sync::{Arc, LazyLock};

use codemirror_state::{
    Assoc, ConfigurationError, MapMode, Range, RangeSetUpdate, RangeValue,
    utf16::{EditorState, Extension, RangeSet, StateEffect, StateEffectType, StateField},
};

static MARK: LazyLock<StateEffectType<usize>> = LazyLock::new(|| {
    StateEffectType::with_mapping(|pos, changes| {
        changes.map_pos(*pos, Assoc::Before, MapMode::TrackAfter)
    })
});

#[derive(Clone)]
struct Close;

impl RangeValue for Close {
    fn start_side(&self) -> i32 {
        1
    }

    fn end_side(&self) -> i32 {
        -1
    }
}

#[derive(Default)]
pub(super) struct Tracked(RangeSet<Close>);

impl Tracked {
    pub(super) fn at(&self, pos: usize) -> bool {
        self.0
            .iter(pos)
            .take_while(|range| range.from <= pos)
            .any(|range| range.from == pos)
    }
}

static TRACKED: LazyLock<StateField<Tracked>> = LazyLock::new(|| {
    StateField::new(
        |_| Ok(Tracked::default()),
        |tracked: &Tracked, update| {
            let plan = update.transaction();
            let mapped = tracked
                .0
                .map_desc(update.changes())
                .map_err(|_| ConfigurationError::InvalidFieldData)?;
            let text = update.state().text();
            let keep_line = plan
                .selection
                .as_ref()
                .and_then(|sel| text.line_at(sel.main().head()));
            let mut keep = |range: &Range<Close>| {
                keep_line
                    .as_ref()
                    .is_none_or(|line| (line.range.start..=line.range.end).contains(&range.from))
            };
            let add = plan
                .effects
                .iter()
                .filter_map(|effect| {
                    let &pos = effect.get(&MARK)?;
                    // A mark is one unit, even when that splits a surrogate pair.
                    (pos < text.len()).then(|| Close.range(pos, pos + 1))
                })
                .collect();
            let ranges = mapped
                .update(RangeSetUpdate {
                    add,
                    sort: true,
                    filter: keep_line.as_ref().map(|_| &mut keep as _),
                    filter_range: None,
                })
                .map_err(|_| ConfigurationError::InvalidFieldData)?;
            Ok(Tracked(ranges))
        },
    )
});

pub(super) fn extension() -> Extension {
    (&*TRACKED).into()
}

pub(super) fn mark(pos: usize) -> StateEffect {
    MARK.of(pos)
}

pub(super) fn get(state: &EditorState) -> Result<Option<Arc<Tracked>>, ConfigurationError> {
    state.field(&TRACKED)
}
