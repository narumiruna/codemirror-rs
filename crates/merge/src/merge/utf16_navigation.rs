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
    move_by_range(state, chunks.len(), forward, |i| {
        let r = chunks[i].range(side);
        r.start as i64..r.end as i64
    })
}

pub(super) fn move_by_range(
    state: &EditorState,
    len: usize,
    forward: bool,
    range: impl Fn(usize) -> std::ops::Range<i64>,
) -> Result<Option<TransactionPlan>, EditError> {
    if len == 0 {
        return Ok(None);
    }
    let head = state.selection().main().head() as i64;
    let mut index = 0;
    for i in (0..len).rev() {
        let range = range(i);
        if range.end < head {
            index = i + 1;
            break;
        }
        if range.start <= head {
            if len == 1 {
                return Ok(None);
            }
            index = i + usize::from(forward);
            break;
        }
    }
    if !forward {
        index += len - 1;
    }
    let r = range(index % len);
    let range = usize::try_from(r.start).map_err(|_| EditError::InvalidRange)?
        ..usize::try_from(r.end).map_err(|_| EditError::InvalidRange)?;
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
