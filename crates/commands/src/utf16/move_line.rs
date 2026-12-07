use codemirror_state::{
    EditError, Transaction,
    utf16::{Change, ChangeSet, EditorState, Text, TransactionPlan, numeric},
};

use super::lines::{LineBlock, reparse_with_break, selected_blocks};

/// Move each selected block of stored lines up one line. Group selections on
/// the same or adjacent lines. A nonempty selection ending at a line start
/// does not include that line. Drop blocked top ranges if another block moves.
/// Pass the original primary index to selection creation even if a blocked
/// range was dropped. A missing main stays visible to filters. A checked
/// editor cannot adopt that proposal unless a filter repairs it.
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
        let distance = (width + 1) as f64;
        let shift = |pos: usize| {
            if down {
                (pos as f64 + distance).min(text.len() as f64)
            } else {
                pos as f64 - distance
            }
        };
        for range in &original.ranges()[selections] {
            ranges.push(numeric::SelectionRange::new(
                shift(range.anchor()),
                shift(range.head()),
            ));
        }
    }
    if changes.is_empty() {
        return Ok(None);
    }
    let changes = ChangeSet::of(text.len(), changes)?;
    if ranges
        .iter()
        .any(|range| range.to > changes.new_length() as f64)
    {
        return Err(EditError::InvalidSelection);
    }
    let selection = numeric::EditorSelection::create(ranges, original.main_index() as f64)?;
    let mut plan = TransactionPlan::new(changes);
    plan.set_numeric_selection(selection);
    plan.scroll_into_view = true;
    plan.annotations
        .push(Transaction::user_event_annotation().of("move.line".into()));
    Ok(Some(plan))
}
