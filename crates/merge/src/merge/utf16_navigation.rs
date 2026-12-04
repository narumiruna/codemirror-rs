use codemirror_state::{
    EditError, Transaction,
    utf16::{ChangeSet, EditorSelection, EditorState, SelectionRange, TransactionPlan},
};
use codemirror_view::view::utf16::{SCROLL_INTO_VIEW, ScrollTarget};

use super::{Side, Utf16Chunk, unified_merge_state_utf16};

/// Plan a move to the next changed chunk in a lossless unified editor.
/// Wrap at the end. A single chunk under the caret is not handled.
pub fn go_to_next_chunk_utf16(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    unified_move(state, true)
}

/// Plan a move to the previous changed chunk in a lossless unified editor.
/// Wrap at the start. A single chunk under the caret is not handled.
pub fn go_to_previous_chunk_utf16(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    unified_move(state, false)
}

fn unified_move(state: &EditorState, forward: bool) -> Result<Option<TransactionPlan>, EditError> {
    let Some(merge) = unified_merge_state_utf16(state)? else {
        return Ok(None);
    };
    move_by_chunk(state, merge.chunks(), Side::B, forward)
}

pub(super) fn move_by_chunk(
    state: &EditorState,
    chunks: &[Utf16Chunk],
    side: Side,
    forward: bool,
) -> Result<Option<TransactionPlan>, EditError> {
    if chunks.is_empty() {
        return Ok(None);
    }
    let head = state.selection().main().head();
    let mut index = 0;
    for (i, chunk) in chunks.iter().enumerate().rev() {
        let range = chunk.range(side);
        if range.end < head {
            index = i + 1;
            break;
        }
        if range.start <= head {
            if chunks.len() == 1 {
                return Ok(None);
            }
            index = i + usize::from(forward);
            break;
        }
    }
    if !forward {
        index += chunks.len() - 1;
    }
    let range = chunks[index % chunks.len()].range(side);
    let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), [])?);
    plan.selection = Some(EditorSelection::single(range.start, range.start));
    plan.annotations
        .push(Transaction::user_event_annotation().of("select.byChunk".into()));
    plan.effects
        .push(SCROLL_INTO_VIEW.of(ScrollTarget::new(SelectionRange::new(
            range.end,
            range.start,
        ))));
    Ok(Some(plan))
}
