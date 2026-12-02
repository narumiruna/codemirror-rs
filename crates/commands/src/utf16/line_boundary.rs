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
    let length = state.text().len();
    delete_by(state, |range| {
        let target = measured(geometry, range, direction, true, length)?.head();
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
    let at = start.head();
    let length = state.text().len();
    let block = geometry
        .line_block_at(at)
        .filter(|range| range.start <= at && at <= range.end && range.end <= length)
        .ok_or(EditError::InvalidRange)?;
    let edge = if direction == Assoc::After {
        block.end
    } else {
        block.start
    };
    let mut moved = measured(geometry, start, direction, true, length)?;
    if moved.head() == at && at != edge {
        moved = measured(geometry, start, direction, false, length)?;
    }
    if direction == Assoc::Before && moved.head() == block.start && !block.is_empty() {
        let prefix = state.slice_doc(block.start..(block.start + 100).min(block.end))?;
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

fn measured(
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
