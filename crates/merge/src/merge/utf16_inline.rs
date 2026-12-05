//! Headless inline projection for lossless unified merge.

use std::ops::Range;

use crate::{
    ConfigurationError,
    utf16::{EditorState, Text},
};

use super::{Side, Utf16Chunk, unified_merge_state_utf16};

/// Deleted original text to show before a position in the draft.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16InlineMergeDeletion {
    /// Draft position in UTF-16 units.
    pub at: usize,
    /// UTF-16 range in the original document. It can split a surrogate pair.
    pub original: Range<usize>,
}

/// Inline presentation of one lossless unified merge chunk.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16InlineMergeChunk {
    /// UTF-16 starts of the draft lines to mark in the body and gutter.
    pub lines: Vec<usize>,
    /// Read-only original text to show inline.
    pub deleted: Vec<Utf16InlineMergeDeletion>,
    /// UTF-16 ranges of inserted or changed draft text.
    pub changed: Vec<Range<usize>>,
}

/// Plan inline presentation for a current lossless unified merge chunk, as
/// in the pinned `allowInlineDiffs` option. Return `None` if the chunk is absent
/// or uses block presentation. Both sides must cover the same number of
/// stored lines, fewer than ten. A deletion with LF, or too many deleted
/// units, uses block presentation. Literal CR does not end a line here.
/// This query does not install decorations, render widgets, or edit either side.
pub fn inline_merge_chunk_utf16(
    state: &EditorState,
    index: usize,
) -> Result<Option<Utf16InlineMergeChunk>, ConfigurationError> {
    Ok(unified_merge_state_utf16(state)?
        .and_then(|merge| inline_chunk(merge.original(), state.text(), merge.chunks().get(index)?)))
}

pub(super) fn inline_chunk(
    a: &Text,
    b: &Text,
    chunk: &Utf16Chunk,
) -> Option<Utf16InlineMergeChunk> {
    let start_a = chunk.range(Side::A).start;
    let start_b = chunk.range(Side::B).start;
    let end_a = chunk.end(Side::A);
    let end_b = chunk.end(Side::B);
    let first_a = a.line_at(start_a)?.number;
    let first_b = b.line_at(start_b)?.number;
    let last_b = b.line_at(end_b)?.number;
    let lines = a.line_at(end_a)?.number - first_a + 1;
    if lines >= 10 || last_b - first_b + 1 != lines {
        return None;
    }
    let budget = (end_a - start_a).checked_sub(lines * 2)?;
    if budget == 0 {
        return None;
    }
    let mut deleted_units = 0;
    let mut deleted = Vec::new();
    let mut changed = Vec::new();
    for edit in chunk.absolute_changes() {
        if !edit.a.is_empty() {
            deleted_units += edit.a.len();
            if deleted_units >= budget || a.iter_units(edit.a.clone()).ok()?.any(|unit| unit == 10)
            {
                return None;
            }
            deleted.push(Utf16InlineMergeDeletion {
                at: edit.b.start,
                original: edit.a,
            });
        }
        if !edit.b.is_empty() {
            changed.push(edit.b);
        }
    }
    let lines = (first_b..=last_b)
        .map(|number| b.line(number).map(|line| line.range.start))
        .collect::<Option<_>>()?;
    Some(Utf16InlineMergeChunk {
        lines,
        deleted,
        changed,
    })
}
