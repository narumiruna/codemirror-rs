use codemirror_state::{
    EditError,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, SelectionRange, Text, TransactionPlan,
    },
};

use super::{
    lines::{LineBlock, reparse_with_break, selected_blocks},
    plan_with_selection,
};

/// Move each selected block of stored lines up one line. Group selections on
/// the same or adjacent lines. A nonempty selection ending at a line start
/// does not include that line. Drop blocked top ranges if another block moves.
/// Keep the old primary index if it still exists, or use the last range.
///
/// Reparse only the moved neighbor and its separator using the state's line
/// policy. Shift the selected endpoints by the neighbor's original UTF-16
/// width plus one stored break, and reset selection metadata. Return an error
/// if reparsing leaves an endpoint outside the result. Return `None` if
/// read-only or if no block can move. The plan requests reveal with the
/// `move.line` user event.
pub fn move_line_up(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    move_line(state, false)
}

/// Move each selected block of stored lines down one line. Drop blocked bottom
/// ranges if another block moves. Cap shifted endpoints at the old document
/// end. Otherwise follow the rules of [`move_line_up`].
pub fn move_line_down(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    move_line(state, true)
}

fn move_line(state: &EditorState, down: bool) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let text = state.text();
    let original = state.selection();
    let mut changes = Vec::new();
    let mut ranges = Vec::new();
    for LineBlock { lines, selections } in selected_blocks(state)? {
        let neighbor_at = if down {
            if lines.end == text.len() {
                continue;
            }
            lines.end + 1
        } else {
            let Some(at) = lines.start.checked_sub(1) else {
                continue;
            };
            at
        };
        let neighbor = text
            .line_at(neighbor_at)
            .ok_or(EditError::InvalidSelection)?;
        let width = neighbor.range.len();
        let (remove, insert_at) = if down {
            (lines.end..neighbor.range.end, lines.start)
        } else {
            (neighbor.range.start..lines.start, lines.end)
        };
        let insert = reparse_with_break(state, neighbor.range, down)?;
        changes.push(Change::new(remove, Text::default()));
        changes.push(Change::new(insert_at..insert_at, insert));
        let shift = |pos: usize| {
            if down {
                Ok((pos + width + 1).min(text.len()))
            } else {
                pos.checked_sub(width + 1)
                    .ok_or(EditError::InvalidSelection)
            }
        };
        for range in &original.ranges()[selections] {
            ranges.push(SelectionRange::new(
                shift(range.anchor())?,
                shift(range.head())?,
            ));
        }
    }
    if changes.is_empty() {
        return Ok(None);
    }
    let changes = ChangeSet::of(text.len(), changes)?;
    if ranges.iter().any(|range| range.to() > changes.new_length()) {
        return Err(EditError::InvalidSelection);
    }
    let main = original.main_index().min(ranges.len() - 1);
    let selection = EditorSelection::new(ranges, main)?;
    Ok(Some(plan_with_selection(
        changes,
        selection,
        "move.line",
        true,
    )))
}
