use std::cmp::Ordering;

use super::super::{
    CommandResult, Direction,
    delete::{delete_range, finish_deletion},
    inside_crlf,
    lines::delete_line_by,
    motion::{GroupStyle, group_boundary},
    unchanged,
};
use super::{
    Backward, Forward, Geometry, VisualCursor, VisualDirection, VisualGeometry, VisualSelection,
    move_by_group,
};
use crate::{
    Assoc, EditError, EditorState,
    view::cursor::{VerticalGeometry, move_vertically},
};

/// Delete the touched logical lines, not just the displayed rows. Move each
/// head down in the original layout before mapping the carets through the
/// deletions. The layout must describe the current state in UTF-8 bytes.
///
/// With wrapping, pass the default line height in client units and supply the
/// line block even for measured heads. Move from the measured caret to half
/// that height below the line block. Without wrapping (pass `None`), or when
/// the caret is unmeasured, use the default vertical scan. The scan uses the
/// selection's affinity and goal column and skips atomic ranges.
///
/// Return `None` for a read-only state, if required geometry is unavailable or
/// invalid, or if joining the remaining text creates a new CRLF pair.
/// Apply the returned transaction through state to run transaction filters.
pub fn delete_line(
    state: &EditorState,
    geometry: &dyn VerticalGeometry,
    wrapped_line_height: Option<f64>,
) -> CommandResult {
    delete_line_by(state, |text, range| {
        let head = range.head();
        if inside_crlf(text.raw, head) || inside_crlf(text.raw, range.anchor()) {
            return None;
        }
        let mut distance = None;
        if let Some(height) = wrapped_line_height {
            if !height.is_finite() || height < 0.0 {
                return None;
            }
            let block = geometry.line_block_at(head);
            if let Some(coords) = geometry.coords_at(head, range.assoc().unwrap_or(Assoc::After)) {
                let block = block?;
                if !text.lines.is_valid_range(block.from..head)
                    || inside_crlf(text.raw, block.from)
                    || !(0.0..f64::INFINITY).contains(&(block.bottom - block.top))
                    || !(0.0..f64::INFINITY).contains(&(coords.bottom - coords.top))
                {
                    return None;
                }
                distance = Some((block.bottom - coords.bottom) + height / 2.0);
            }
        }
        move_vertically(text.lines, range, true, distance, geometry)
            .filter(|cursor| !inside_crlf(text.raw, cursor.head()))
    })
}

fn delete_at(
    state: &EditorState,
    raw: &dyn VisualGeometry,
    selection: &VisualSelection,
    mut endpoint: impl FnMut(&Geometry<'_>, VisualCursor) -> Result<Option<usize>, EditError>,
) -> CommandResult {
    if state.read_only() {
        return Ok(None);
    }
    let geometry = Geometry::new(state, raw, selection)?;
    let source = state.text().as_str();
    let mut cursors = selection.cursors.iter().copied();
    let mut event = "delete.selection";
    let mut unsupported = false;
    let transaction = state.change_by_range(|range| {
        let cursor = cursors.next().expect("one cursor per range");
        if unsupported {
            return Ok(unchanged(range));
        }
        let span = range.range();
        let deleted = if span.is_empty() {
            let at = cursor.head;
            let Some(target) = endpoint(&geometry, cursor)? else {
                unsupported = true;
                return Ok(unchanged(range));
            };
            let direction = match target.cmp(&at) {
                Ordering::Less => {
                    event = "delete.backward";
                    Backward
                }
                Ordering::Greater => {
                    event = "delete.forward";
                    Forward
                }
                Ordering::Equal => return Ok(unchanged(range)),
            };
            let target = geometry.skip_atoms(target, direction, 0);
            at.min(target)..at.max(target)
        } else {
            geometry.skip_atoms(span.start, Backward, 0)..geometry.skip_atoms(span.end, Forward, 0)
        };
        delete_range(source, deleted, range.head())
    })?;
    Ok(if unsupported {
        None
    } else {
        finish_deletion(state, transaction, event)
    })
}

/// Delete back to the preceding logical group boundary, or delete a selection.
/// Like [`crate::delete_group_backward`], but extend deletion endpoints out of
/// atomic ranges. Clear the deleted range's goal column and bidi level. Use
/// the caret association rule of [`crate::delete_char_forward`].
pub fn delete_group_backward(
    state: &EditorState,
    geometry: &dyn VisualGeometry,
    selection: &VisualSelection,
) -> CommandResult {
    delete_at(state, geometry, selection, |_, cursor| {
        Ok(Some(group_boundary(
            state,
            cursor.head,
            Direction::Backward,
            GroupStyle::Delete,
        )))
    })
}

/// Delete forward to the next logical group boundary, or delete a selection.
/// Like [`crate::delete_group_forward`], but extend deletion endpoints out of
/// atomic ranges. Use the same caret metadata rules as [`delete_group_backward`].
pub fn delete_group_forward(
    state: &EditorState,
    geometry: &dyn VisualGeometry,
    selection: &VisualSelection,
) -> CommandResult {
    delete_at(state, geometry, selection, |_, cursor| {
        Ok(Some(group_boundary(
            state,
            cursor.head,
            Direction::Forward,
            GroupStyle::Delete,
        )))
    })
}

/// Delete a visual group and any following whitespace, or delete a selection.
/// Use the host's visual cluster walk for carets and honor atomic ranges. A
/// missing walk for any caret leaves the command unhandled. Use the same
/// caret metadata rules as [`delete_group_backward`].
pub fn delete_group_forward_win(
    state: &EditorState,
    geometry: &dyn VisualGeometry,
    selection: &VisualSelection,
) -> CommandResult {
    delete_at(state, geometry, selection, |geometry, cursor| {
        // Upstream's moveByChar applies the motion rule before deleteBy checks
        // the endpoint again using the deletion rule.
        move_by_group(state, geometry.raw, cursor, Forward, true)
            .map(|target| {
                geometry
                    .skip_motion_atoms(cursor, target)
                    .map(|target| target.head)
            })
            .transpose()
    })
}

fn delete_boundary(
    state: &EditorState,
    raw: &dyn VisualGeometry,
    selection: &VisualSelection,
    direction: VisualDirection,
) -> CommandResult {
    let source = state.text().as_str();
    delete_at(state, raw, selection, |geometry, cursor| {
        let at = cursor.head;
        let edge = geometry.line_boundary(cursor, direction)?.head;
        // At the wrap edge, delete one scalar in this direction. The
        // browser can delete one UTF-16 unit; Rust cannot split a scalar.
        Ok(Some(match direction {
            Backward if edge < at => edge,
            Forward if edge > at => edge,
            Backward if source[..at].ends_with("\r\n") => at - 2,
            Forward if source[at..].starts_with("\r\n") => at + 2,
            Backward => source[..at]
                .char_indices()
                .next_back()
                .map_or(at, |(pos, _)| pos),
            Forward => at + source[at..].chars().next().map_or(0, char::len_utf8),
        }))
    })
}

/// Delete each selection, or delete back to the start of its displayed row.
/// If that does not move backward, delete one scalar or line break instead.
/// Use the same caret metadata rules as [`delete_group_backward`].
pub fn delete_line_boundary_backward(
    state: &EditorState,
    geometry: &dyn VisualGeometry,
    selection: &VisualSelection,
) -> CommandResult {
    delete_boundary(state, geometry, selection, Backward)
}

/// Delete each selection, or delete forward to the end of its displayed row.
/// If that does not move forward, delete one scalar or line break instead.
/// Use the same caret metadata rules as [`delete_group_backward`].
pub fn delete_line_boundary_forward(
    state: &EditorState,
    geometry: &dyn VisualGeometry,
    selection: &VisualSelection,
) -> CommandResult {
    delete_boundary(state, geometry, selection, Forward)
}
