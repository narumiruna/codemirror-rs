//! Rectangular drag selection in exact document units.

use std::{
    num::NonZeroUsize,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    Assoc, EditError, MapMode,
    utf16::{
        ChangeDesc, EditorSelection, EditorState, Extension, Facet, SelectionRange, Text,
        count_column, find_column,
    },
};

pub use crate::view::selection_layers::{
    CrosshairCursor, CrosshairModifier, RectangleHit, RectangleStartEvent,
    RectangularSelectionFilter, RectangularSelectionOptions, crosshair_cursor,
};

static FILTERS: LazyLock<Facet<RectangularSelectionFilter, Vec<RectangularSelectionFilter>>> =
    LazyLock::new(Facet::collect);
const MAX_OFFSET: usize = 2_000;

/// Register a drag style. The host calls [`RectangularSelection::start`]
/// with the pointer event and its hit test in UTF-16 units.
pub fn rectangular_selection(options: RectangularSelectionOptions) -> Extension {
    FILTERS.of(options
        .event_filter
        .unwrap_or_else(|| Arc::new(|event| event.button == 0 && event.modifiers.alt)))
}

#[derive(Clone, Copy, Debug)]
struct Endpoint {
    line: usize,
    units: usize,
    column: Option<usize>,
}

impl Endpoint {
    fn from_hit(text: &Text, tab_size: NonZeroUsize, hit: RectangleHit) -> Result<Self, EditError> {
        let line = text.line_at(hit.position).ok_or(EditError::InvalidRange)?;
        let units = hit.position - line.range.start;
        let column = if units > MAX_OFFSET {
            None
        } else if hit.position == line.range.end {
            hit.line_end_column
        } else {
            Some(count_column(&line.text.to_units(), tab_size, units))
        };
        Ok(Self {
            line: line.number,
            units,
            column,
        })
    }
}

/// One accepted drag style. The host supplies hit tests, a column estimate
/// at line ends, and pointer lifecycle. Columns use logical lines and tab
/// stops, not display wraps or bidi geometry.
#[derive(Clone, Debug)]
pub struct RectangularSelection {
    start: Endpoint,
    initial: EditorSelection,
}

impl RectangularSelection {
    /// Start a drag when a registered filter matches. Every in-bounds unit
    /// position is valid, even if it falls inside a surrogate pair.
    pub fn start(
        state: &EditorState,
        event: RectangleStartEvent,
        hit: RectangleHit,
    ) -> Result<Option<Self>, EditError> {
        if !state.facet(&FILTERS)?.iter().any(|filter| filter(event)) {
            return Ok(None);
        }
        Ok(Some(Self {
            start: Endpoint::from_hit(state.text(), state.tab_size(), hit)?,
            initial: state.selection().clone(),
        }))
    }

    /// Map the original start line and initial selection through an accepted
    /// document change. Keep the starting column and clip the raw offset to
    /// the length of the mapped line.
    pub fn update(
        &mut self,
        previous: &EditorState,
        state: &EditorState,
        changes: &ChangeDesc,
    ) -> Result<(), EditError> {
        if changes.length() != previous.text().len() || changes.new_length() != state.text().len() {
            return Err(EditError::InvalidRange);
        }
        if changes.is_empty() {
            return Ok(());
        }
        let start = previous
            .text()
            .line(self.start.line)
            .ok_or(EditError::InvalidRange)?
            .range
            .start;
        let mapped = changes
            .map_pos(start, Assoc::Before, MapMode::Simple)
            .ok_or(EditError::InvalidRange)?;
        let line = state
            .text()
            .line_at(mapped)
            .ok_or(EditError::InvalidRange)?;
        let initial = self.initial.map_desc(changes, Assoc::Before)?;
        self.start.line = line.number;
        self.start.units = self.start.units.min(line.range.len());
        self.initial = initial;
        Ok(())
    }

    /// Plan selection ranges in source order, with the first as the primary
    /// range. In `multiple` mode, retain the mapped initial ranges too.
    /// Without column data, use the pinned raw-offset rule. Its ranges may
    /// cross stored breaks; a range past EOF returns `InvalidSelection`.
    pub fn selection(
        &self,
        state: &EditorState,
        hit: Option<RectangleHit>,
        multiple: bool,
    ) -> Result<EditorSelection, EditError> {
        let Some(hit) = hit else {
            return Ok(self.initial.clone());
        };
        let text = state.text();
        let tab = state.tab_size();
        let a = self.start;
        let b = Endpoint::from_hit(text, tab, hit)?;
        let mut ranges = Vec::new();
        for number in a.line.min(b.line)..=a.line.max(b.line) {
            let line = text.line(number).ok_or(EditError::InvalidRange)?;
            let (from, to) = match (a.column, b.column) {
                (Some(x), Some(y)) if a.units.max(b.units) <= MAX_OFFSET => {
                    let units = line.text.to_units();
                    let Some(from) = find_column(&units, x.min(y), tab, true) else {
                        ranges.push(SelectionRange::new(line.range.end, line.range.end));
                        continue;
                    };
                    let to = find_column(&units, x.max(y), tab, false).unwrap();
                    (line.range.start + from, line.range.start + to)
                }
                _ => {
                    let end = a.units.max(b.units);
                    if line.range.len() > end {
                        continue;
                    }
                    let to = line
                        .range
                        .end
                        .checked_add(end)
                        .filter(|&pos| pos <= text.len())
                        .ok_or(EditError::InvalidSelection)?;
                    (line.range.start + a.units.min(b.units), to)
                }
            };
            ranges.push(SelectionRange::new(from, to));
        }
        if ranges.is_empty() {
            return Ok(self.initial.clone());
        }
        if multiple {
            ranges.extend_from_slice(self.initial.ranges());
        }
        EditorSelection::new(ranges, 0)
    }
}
