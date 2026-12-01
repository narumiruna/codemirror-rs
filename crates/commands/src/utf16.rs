//! Logical character commands for lossless UTF-16 states.
//!
//! Movement is in document order, not visual bidi order. These commands
//! follow CodeMirror Commands 6.11.2's logical character bindings. The
//! host handles key events, undo annotations, and scrolling.

use codemirror_state::{
    Assoc, EditError,
    utf16::{
        ChangeSet, EditorSelection, EditorState, SelectionRange, TransactionPlan,
        find_cluster_break,
    },
};

/// Move each caret by one logical cluster or collapse a nonempty range to
/// its boundary in `direction`. `None` means the command did not change the
/// selection, including the caret association. The plan requests reveal.
pub fn cursor_char_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    logical_char(state, direction, false)
}

/// Move each head by one logical cluster. Keep the anchor, unless an
/// undirectional range's endpoints must swap to extend in `direction`.
/// Ignore association-only differences when testing for a no-op.
pub fn select_char_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    logical_char(state, direction, true)
}

fn logical_char(
    state: &EditorState,
    direction: Assoc,
    extend: bool,
) -> Result<Option<TransactionPlan>, EditError> {
    let start = state.selection();
    let forward = direction == Assoc::After;
    let mut ranges = Vec::with_capacity(start.ranges().len());
    for range in start.ranges() {
        let range = *range;
        let target = if extend {
            let (anchor, head) =
                if range.undirectional() && (range.head() >= range.anchor()) != forward {
                    (range.head(), range.anchor())
                } else {
                    (range.anchor(), range.head())
                };
            let head = move_head(state, head, direction)?;
            EditorSelection::range(anchor, head.head(), None, None, head.assoc())
        } else if range.is_empty() {
            move_head(state, range.head(), direction)?
        } else {
            EditorSelection::cursor(
                if forward { range.to() } else { range.from() },
                None,
                None,
                None,
            )
        };
        ranges.push(target);
    }
    let selection = EditorSelection::new(ranges, start.main_index())?;
    if selection.equals(start, !extend) {
        return Ok(None);
    }
    Ok(Some(TransactionPlan {
        changes: ChangeSet::of(state.text().len(), [])?,
        selection: Some(selection),
        scroll_into_view: true,
    }))
}

fn move_head(
    state: &EditorState,
    head: usize,
    direction: Assoc,
) -> Result<SelectionRange, EditError> {
    let text = state.text();
    let line = text.line_at(head).ok_or(EditError::InvalidSelection)?;
    let at = match direction {
        Assoc::Before if head == line.range.start => head.saturating_sub(1),
        Assoc::After if head == line.range.end => (head + 1).min(text.len()),
        _ => {
            let within = head - line.range.start;
            let next = find_cluster_break(&line.text.to_units(), within, direction, true)
                .ok_or(EditError::InvalidSelection)?;
            line.range.start + next
        }
    };
    let assoc = match direction {
        Assoc::Before => Assoc::After,
        Assoc::After => Assoc::Before,
    };
    Ok(EditorSelection::cursor(at, Some(assoc), None, None))
}
