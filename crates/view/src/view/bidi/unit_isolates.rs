//! Line-local run ordering from installed UTF-16 isolation marks.

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    EditError,
    utf16::{EditorState, Facet, RangeSet},
};

use super::{BidiIsolate, BidiSpan, Direction, Isolates, MAX_LINE_UNITS, bidi_spans_utf16, order};
use crate::view::MarkDecoration;

type MarkSet = Arc<RangeSet<MarkDecoration>>;

/// Isolation marks in extension precedence order, with document-relative
/// UTF-16 offsets. A direction of `None` requests automatic direction.
pub static UNIT_BIDI_ISOLATED_RANGES: LazyLock<Facet<MarkSet, Vec<MarkSet>>> =
    LazyLock::new(Facet::collect);

/// Read the isolation tree for a one-based stored line. Clip marks to the
/// line and split crossing marks into nested isolates in layer order.
/// Endpoints count line-relative UTF-16 units. Automatic directions stay
/// unresolved until the line text is ordered.
pub fn line_isolates_utf16(
    state: &EditorState,
    line_number: usize,
) -> Result<Vec<BidiIsolate>, EditError> {
    let line = state
        .text()
        .line(line_number)
        .ok_or(EditError::InvalidRange)?;
    isolates(state, line.range)
}

/// Read the visual order of a one-based stored line with its installed
/// isolation marks. The host supplies the base direction. The result uses
/// line-relative UTF-16 units and fresh ordering state. As in View, lines
/// longer than 4,096 units return one LTR span without consulting marks.
pub fn line_bidi_spans_utf16(
    state: &EditorState,
    line_number: usize,
    direction: Direction,
) -> Result<Vec<BidiSpan>, EditError> {
    let line = state
        .text()
        .line(line_number)
        .ok_or(EditError::InvalidRange)?;
    if line.range.len() > MAX_LINE_UNITS {
        return Ok(order::trivial(line.range.len(), Direction::Ltr));
    }
    let isolates = isolates(state, line.range)?;
    bidi_spans_utf16(&line.text.to_units(), direction, &isolates)
}

fn isolates(state: &EditorState, range: Range<usize>) -> Result<Vec<BidiIsolate>, EditError> {
    if range.is_empty() {
        return Ok(Vec::new());
    }
    isolates_from_sets(&state.facet(&UNIT_BIDI_ISOLATED_RANGES)?, range)
}

/// Order an addressable line using its snapshot's isolation facet without
/// projecting a selection. The line range is in document coordinates.
pub fn bidi_spans_from_marks_utf16(
    units: &[u16],
    range: Range<usize>,
    direction: Direction,
    sources: &[MarkSet],
) -> Result<Vec<BidiSpan>, EditError> {
    if range.len() != units.len() {
        return Err(EditError::InvalidRange);
    }
    if units.len() > MAX_LINE_UNITS {
        return Ok(order::trivial(units.len(), Direction::Ltr));
    }
    bidi_spans_utf16(units, direction, &isolates_from_sets(sources, range)?)
}

fn isolates_from_sets(
    sources: &[MarkSet],
    range: Range<usize>,
) -> Result<Vec<BidiIsolate>, EditError> {
    let sets: Vec<_> = sources.iter().map(Arc::as_ref).collect();
    let mut visitor = Isolates {
        start: range.start,
        result: Vec::new(),
        valid: true,
        text: None,
    };
    RangeSet::spans(&sets, range.start, range.end, &mut visitor, None);
    if !visitor.valid {
        return Err(EditError::InvalidRange);
    }
    Ok(visitor.result)
}
