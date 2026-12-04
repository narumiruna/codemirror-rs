use codemirror_language::utf16::{BracketConfig, match_brackets};
use codemirror_state::{
    Assoc, EditError,
    utf16::{ChangeSet, EditorSelection, EditorState, SelectionRange, TransactionPlan},
};

use super::{move_selection, plan_with_selection};

/// Replace the selection with one caret at the document start and request reveal.
pub fn cursor_doc_start(state: &EditorState) -> Result<TransactionPlan, EditError> {
    plan(state, EditorSelection::single(0, 0), true)
}

/// Replace the selection with one caret at the document end and request reveal.
pub fn cursor_doc_end(state: &EditorState) -> Result<TransactionPlan, EditError> {
    let end = state.text().len();
    plan(state, EditorSelection::single(end, end), true)
}

/// Extend the primary range to the document start and discard secondary ranges.
pub fn select_doc_start(state: &EditorState) -> Result<TransactionPlan, EditError> {
    plan(
        state,
        EditorSelection::single(state.selection().main().anchor(), 0),
        true,
    )
}

/// Extend the primary range to the document end and discard secondary ranges.
pub fn select_doc_end(state: &EditorState) -> Result<TransactionPlan, EditError> {
    plan(
        state,
        EditorSelection::single(state.selection().main().anchor(), state.text().len()),
        true,
    )
}

/// Select the entire document without requesting reveal.
pub fn select_all(state: &EditorState) -> Result<TransactionPlan, EditError> {
    plan(state, EditorSelection::single(0, state.text().len()), false)
}

/// Keep only the primary range, or collapse a single nonempty range to its
/// head. Return `None` if the state already has only one caret.
pub fn simplify_selection(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    let selection = state.selection();
    let range = selection.main();
    let next = if selection.ranges().len() > 1 {
        EditorSelection::new(vec![range], 0)?
    } else if !range.is_empty() {
        EditorSelection::single(range.head(), range.head())
    } else {
        return Ok(None);
    };
    plan(state, next, true).map(Some)
}

/// Move each caret or selection head to the start of its stored line.
/// This does not consider wrapped rows or block widgets. Return `None`
/// when no position or association changes.
pub fn cursor_line_start(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    cursor_line_edge(state, Assoc::Before)
}

/// Move each caret or selection head to the end of its stored line.
/// Otherwise follow the rules of [`cursor_line_start`].
pub fn cursor_line_end(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    cursor_line_edge(state, Assoc::After)
}

/// Extend each selection to the start of its stored line without using
/// host layout. Undirectional ranges can swap endpoints before extending.
pub fn select_line_start(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    select_line_edge(state, Assoc::Before)
}

/// Extend each selection to the end of its stored line.
/// Otherwise follow the rules of [`select_line_start`].
pub fn select_line_end(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    select_line_edge(state, Assoc::After)
}

/// Move each selection head to a bracket partner. Use installed syntax
/// and stock text pairs. Move to a mismatch if it has a partner range.
/// Preserve ranges with no partner.
pub fn cursor_matching_bracket(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    matching_bracket(state, false)
}

/// Move each selection head to a bracket partner and keep its anchor.
pub fn select_matching_bracket(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    matching_bracket(state, true)
}

fn matching_bracket(
    state: &EditorState,
    extend: bool,
) -> Result<Option<TransactionPlan>, EditError> {
    let original = state.selection();
    let mut ranges = Vec::new();
    let mut found = false;
    for &range in original.ranges() {
        let head = range.head();
        let config = BracketConfig::default();
        let mut matched = match_brackets(state, head, Assoc::Before, config)?;
        if matched.is_none() {
            matched = match_brackets(state, head, Assoc::After, config)?;
        }
        if matched.is_none() && head > 0 {
            matched = match_brackets(state, head - 1, Assoc::After, config)?;
        }
        if matched.is_none() && head < state.text().len() {
            matched = match_brackets(state, head + 1, Assoc::Before, config)?;
        }
        ranges.push(
            if let Some(pair) = matched
                && let Some(end) = pair.end
            {
                found = true;
                let target = if pair.start.start == head {
                    end.end
                } else {
                    end.start
                };
                if extend {
                    SelectionRange::new(range.anchor(), target)
                } else {
                    EditorSelection::cursor(target, None, None, None)
                }
            } else {
                range
            },
        );
    }
    if !found {
        return Ok(None);
    }
    plan(
        state,
        EditorSelection::new(ranges, original.main_index())?,
        true,
    )
    .map(Some)
}

fn cursor_line_edge(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    move_all(state, |range| {
        let head = line_edge(state, range, direction)?;
        Ok(EditorSelection::cursor(head, Some(direction), None, None))
    })
}

pub(super) fn move_all(
    state: &EditorState,
    move_range: impl FnMut(SelectionRange) -> Result<SelectionRange, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    let original = state.selection();
    let ranges = original
        .ranges()
        .iter()
        .copied()
        .map(move_range)
        .collect::<Result<Vec<_>, EditError>>()?;
    let next = EditorSelection::new(ranges, original.main_index())?;
    if next.equals(original, true) {
        return Ok(None);
    }
    plan(state, next, true).map(Some)
}

fn select_line_edge(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, true, |range| {
        let head = line_edge(state, range, direction)?;
        Ok(EditorSelection::cursor(head, None, None, None))
    })
}

fn line_edge(
    state: &EditorState,
    range: SelectionRange,
    direction: Assoc,
) -> Result<usize, EditError> {
    let line = state
        .text()
        .line_at(range.head())
        .ok_or(EditError::InvalidSelection)?;
    Ok(match direction {
        Assoc::Before => line.range.start,
        Assoc::After => line.range.end,
    })
}

fn plan(
    state: &EditorState,
    selection: EditorSelection,
    reveal: bool,
) -> Result<TransactionPlan, EditError> {
    Ok(plan_with_selection(
        ChangeSet::of(state.text().len(), [])?,
        selection,
        "select",
        reveal,
    ))
}
