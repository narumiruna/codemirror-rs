use crate::{
    Change, ChangeSet, EditError, EditorSelection, EditorState, SelectionRange, Transaction,
    merge::get_chunks,
    view::{SCROLL_INTO_VIEW, ScrollTarget},
};

use super::{Side, original_doc_change_effect, unified_merge_state};

/// A control for a chunk in a unified merge snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MergeControl {
    pub kind: MergeControlKind,
    /// UTF-8 byte position at the start of the chunk in the editor document.
    pub position: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MergeControlKind {
    Accept,
    Reject,
}

/// Prepare an `accept` transaction for the chunk at `position` or the main cursor.
/// Only the original document changes. Return `None` if no chunk is there.
/// Apply the transaction to the state used to prepare it.
pub fn accept_chunk(
    state: &EditorState,
    position: Option<usize>,
) -> Result<Option<Transaction>, EditError> {
    chunk_action(state, position, Side::A)
}

/// Prepare a `revert` transaction for the chunk at `position` or the main cursor.
/// The proposed changes are scoped to the current editor document's byte length
/// before its filters run. The edit participates in normal undo history.
/// Return `None` if no chunk is there. Apply the transaction to the state used to prepare it.
pub fn reject_chunk(
    state: &EditorState,
    position: Option<usize>,
) -> Result<Option<Transaction>, EditError> {
    chunk_action(state, position, Side::B)
}

fn chunk_action(
    state: &EditorState,
    position: Option<usize>,
    destination: Side,
) -> Result<Option<Transaction>, EditError> {
    let Some(merge) = unified_merge_state(state)? else {
        return Ok(None);
    };
    let at = position.unwrap_or_else(|| state.selection().main().head());
    let b = state.text();
    if !b.is_char_boundary(at) {
        return Ok(None);
    }
    let Some(chunk) = merge.chunks().iter().find(|chunk| {
        let range = chunk.range(Side::B);
        range.start <= at && at <= chunk.content_end(b, merge.original(), Side::B)
    }) else {
        return Ok(None);
    };

    // Native chunk ranges carry the complete line endings and stop at real EOF.
    let (source, source_side) = match destination {
        Side::A => (b, Side::B),
        Side::B => (merge.original(), Side::A),
    };
    let insert = source
        .slice_string(chunk.range(source_side))
        .ok_or(EditError::InvalidRange)?;
    let changes = ChangeSet::single(Change::new(chunk.range(destination), insert))?;
    Ok(Some(match destination {
        Side::A => Transaction::default()
            .with_effects([original_doc_change_effect(state, changes)?])
            .with_user_event("accept"),
        Side::B => {
            let (changes, _) = changes.into_scoped(b.len())?;
            Transaction::new(changes).with_user_event("revert")
        }
    }))
}

/// Prepare a selection transaction for the next changed chunk, wrapping at the end.
pub fn go_to_next_chunk(state: &EditorState) -> Result<Option<Transaction>, EditError> {
    move_by_chunk(state, true)
}

/// Prepare a selection transaction for the preceding changed chunk, wrapping at the start.
pub fn go_to_previous_chunk(state: &EditorState) -> Result<Option<Transaction>, EditError> {
    move_by_chunk(state, false)
}

fn move_by_chunk(state: &EditorState, forward: bool) -> Result<Option<Transaction>, EditError> {
    let Some((chunks, side)) = get_chunks(state)? else {
        return Ok(None);
    };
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
    let scroll = ScrollTarget::new(SelectionRange::new(range.end, range.start));
    Ok(Some(
        Transaction::default()
            .with_selection(EditorSelection::single(range.start, range.start))
            .with_user_event("select.byChunk")
            .with_effects([SCROLL_INTO_VIEW.of(scroll)]),
    ))
}
