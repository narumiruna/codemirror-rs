use std::ops::Range;

use codemirror_language::utf16::is_indent_whitespace;
use codemirror_state::{
    Assoc, EditError,
    utf16::{EditorSelection, EditorState, SelectionRange, TransactionPlan},
};

use super::{delete::delete_by, move_selection, selection::move_all};

/// Read line blocks and wrapped row bounds from the current host layout.
/// Use logical UTF-16 units, not bytes. The host chooses forward or backward
/// from the input key and text direction before calling the command.
pub trait LineBoundaryGeometry {
    /// Return the full displayed line block that contains `head`.
    fn line_block_at(&mut self, head: usize) -> Option<Range<usize>>;

    /// Return a caret with the association at the requested boundary. Use the
    /// current wrapped row when `include_wrap` is true, and the full block
    /// when false. `None` means that the requested measurement is unavailable.
    fn move_to_boundary(
        &mut self,
        range: SelectionRange,
        direction: Assoc,
        include_wrap: bool,
    ) -> Option<SelectionRange>;
}

/// Use measured row edges when each stored line is one text block. On a
/// wrapped move, query the host with the unit position whose row to use and
/// the logical direction. The host resolves that direction in its layout and
/// returns the edge caret's unit offset and association. A caret associated
/// before its head queries the preceding unit, but never the preceding line.
/// Return `None` from the callback when no row is measured; in that case use
/// the full block edge. Do not use this adapter for folds or widget blocks.
pub fn wrapped_text_geometry<'a>(
    state: &'a EditorState,
    row_edge: impl FnMut(usize, Assoc) -> Option<(usize, Assoc)> + 'a,
) -> impl LineBoundaryGeometry + 'a {
    wrapped_block_geometry(
        state,
        |head| Some(state.text().line_at(head)?.range),
        row_edge,
    )
}

/// Like [`wrapped_text_geometry`], but query the displayed text block, not
/// the stored line. An inline fold can join several stored lines. Both block
/// endpoints and returned hits are document offsets, not visible indices.
/// The host must measure the actual inline runs, including widgets. Use a
/// custom [`LineBoundaryGeometry`] for composite blocks with block widgets.
pub fn wrapped_block_geometry<'a>(
    state: &'a EditorState,
    block_at: impl FnMut(usize) -> Option<Range<usize>> + 'a,
    row_edge: impl FnMut(usize, Assoc) -> Option<(usize, Assoc)> + 'a,
) -> impl LineBoundaryGeometry + 'a {
    WrappedBlock {
        length: state.text().len(),
        block_at,
        row_edge,
    }
}

struct WrappedBlock<B, F> {
    length: usize,
    block_at: B,
    row_edge: F,
}

impl<B, F> LineBoundaryGeometry for WrappedBlock<B, F>
where
    B: FnMut(usize) -> Option<Range<usize>>,
    F: FnMut(usize, Assoc) -> Option<(usize, Assoc)>,
{
    fn line_block_at(&mut self, head: usize) -> Option<Range<usize>> {
        (self.block_at)(head)
            .filter(|block| block.start <= head && head <= block.end && block.end <= self.length)
    }

    fn move_to_boundary(
        &mut self,
        range: SelectionRange,
        direction: Assoc,
        wrap: bool,
    ) -> Option<SelectionRange> {
        let head = range.head();
        let block = self.line_block_at(head)?;
        if wrap {
            let probe =
                head - usize::from(head > block.start && range.assoc() == Some(Assoc::Before));
            if let Some((pos, side)) = (self.row_edge)(probe, direction) {
                return (block.start <= pos && pos <= block.end)
                    .then(|| EditorSelection::cursor(pos, Some(side), None, None));
            }
        }
        Some(EditorSelection::cursor(
            block_edge(&block, direction),
            Some(direction),
            None,
            None,
        ))
    }
}

/// Move each range's head to a measured line boundary. If already at a wrap
/// point, try the full line block. When moving backward to the block start,
/// first move to the end of up to 100 units of indentation. Pressing Home there
/// again moves to the start. An invalid or missing measurement returns an error.
pub fn cursor_line_boundary(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn LineBoundaryGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    move_all(state, |range| boundary(state, range, direction, geometry))
}

/// Extend each range to the measured boundary. Like [`cursor_line_boundary`],
/// honor wrap points and indentation. An undirectional range may first flip.
pub fn select_line_boundary(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn LineBoundaryGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, true, |range| {
        boundary(state, range, direction, geometry)
    })
}

/// Delete each selection, or delete to the measured wrap or line boundary.
/// If the measured endpoint does not advance in `direction`, delete one unit
/// in that direction. Unlike movement, do not repeat the measurement without
/// wrapping or stop at indentation. Expand deletion endpoints inside
/// configured atomic ranges.
pub fn delete_line_boundary(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn LineBoundaryGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    delete_to_edge(state, direction, |range| {
        Ok(measured(geometry, range, direction, true, state.text().len())?.head())
    })
}

/// Move all heads to the measured full line edge, without a wrap or indent stop.
pub fn cursor_line_block_edge(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn LineBoundaryGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    move_all(state, |range| {
        measured(geometry, range, direction, false, state.text().len())
    })
}

/// Extend to the measured full line block edge, without an indent stop.
pub fn select_line_block_edge(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn LineBoundaryGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, true, |range| {
        let edge = block_edge(&line_block(state, range, geometry)?, direction);
        Ok(EditorSelection::cursor(edge, None, None, None))
    })
}

/// Delete to the measured full block edge. At the edge, delete one unit
/// in the indicated direction. Use the same atomic deletion policy as the
/// wrapped boundary command.
pub fn delete_line_block_edge(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn LineBoundaryGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    delete_to_edge(state, direction, |range| {
        Ok(block_edge(&line_block(state, range, geometry)?, direction))
    })
}

fn delete_to_edge(
    state: &EditorState,
    direction: Assoc,
    mut edge: impl FnMut(SelectionRange) -> Result<usize, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    let length = state.text().len();
    delete_by(state, |range| {
        let target = edge(range)?;
        let at = range.head();
        Ok(match direction {
            Assoc::Before if target >= at => at.saturating_sub(1),
            Assoc::After if target <= at => (at + 1).min(length),
            _ => target,
        })
    })
}

fn boundary(
    state: &EditorState,
    start: SelectionRange,
    direction: Assoc,
    geometry: &mut dyn LineBoundaryGeometry,
) -> Result<SelectionRange, EditError> {
    measured_boundary(start, direction, geometry, state.text().len(), |r| {
        state.slice_doc(r)
    })
}

pub(super) fn measured_boundary(
    start: SelectionRange,
    direction: Assoc,
    geometry: &mut dyn LineBoundaryGeometry,
    length: usize,
    slice: impl FnOnce(Range<usize>) -> Result<Vec<u16>, EditError>,
) -> Result<SelectionRange, EditError> {
    let at = start.head();
    let block = valid_block(geometry, at, length)?;
    let edge = block_edge(&block, direction);
    let mut moved = measured(geometry, start, direction, true, length)?;
    if moved.head() == at && at != edge {
        moved = measured(geometry, start, direction, false, length)?;
    }
    if direction == Assoc::Before && moved.head() == block.start && !block.is_empty() {
        let prefix = slice(block.start..block.start.saturating_add(100).min(block.end))?;
        let space = prefix
            .into_iter()
            .take_while(|&unit| is_indent_whitespace(unit))
            .count();
        let target = block
            .start
            .checked_add(space)
            .filter(|&target| target <= length)
            .ok_or(EditError::InvalidSelection)?;
        if space != 0 && target != at {
            moved = EditorSelection::cursor(target, None, None, None);
        }
    }
    Ok(moved)
}

fn line_block(
    state: &EditorState,
    start: SelectionRange,
    geometry: &mut dyn LineBoundaryGeometry,
) -> Result<Range<usize>, EditError> {
    valid_block(geometry, start.head(), state.text().len())
}
pub(super) fn valid_block(
    geometry: &mut dyn LineBoundaryGeometry,
    at: usize,
    length: usize,
) -> Result<Range<usize>, EditError> {
    geometry
        .line_block_at(at)
        .filter(|range| range.start <= at && at <= range.end && range.end <= length)
        .ok_or(EditError::InvalidRange)
}

fn block_edge(block: &Range<usize>, direction: Assoc) -> usize {
    match direction {
        Assoc::Before => block.start,
        Assoc::After => block.end,
    }
}

pub(super) fn measured(
    geometry: &mut dyn LineBoundaryGeometry,
    range: SelectionRange,
    direction: Assoc,
    include_wrap: bool,
    length: usize,
) -> Result<SelectionRange, EditError> {
    geometry
        .move_to_boundary(range, direction, include_wrap)
        .filter(|range| range.is_empty() && range.head() <= length)
        .ok_or(EditError::InvalidSelection)
}
