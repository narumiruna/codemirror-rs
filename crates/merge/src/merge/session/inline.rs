use std::ops::Range;

use crate::{ConfigurationError, EditorState, Text};

use super::{Chunk, Side, unified_merge_state};

/// Deleted original text to show inline before a position in the editor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InlineMergeDeletion {
    /// UTF-8 byte position in the editor document.
    pub at: usize,
    /// UTF-8 byte range in the original document.
    pub original: Range<usize>,
}

/// Paint data for a chunk that can be shown inline in a unified merge.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InlineMergeChunk {
    /// Byte starts of the editor lines to mark in the body and gutter.
    pub lines: Vec<usize>,
    /// Original text to show at the listed positions. It is not editable.
    pub deleted: Vec<InlineMergeDeletion>,
    /// Byte ranges of inserted or changed text in the editor.
    pub changed: Vec<Range<usize>>,
}

/// Plan inline presentation of a current unified merge chunk, corresponding
/// to upstream's opt-in `allowInlineDiffs`. Return `None` if the chunk is
/// absent or should use block presentation instead. This does not install
/// decorations, change the document, or hide accept and reject controls.
pub fn inline_merge_chunk(
    state: &EditorState,
    index: usize,
) -> Result<Option<InlineMergeChunk>, ConfigurationError> {
    Ok(unified_merge_state(state)?.and_then(|merge| {
        let chunk = merge.chunks().get(index)?;
        inline_chunk(merge.original(), state.text(), chunk)
    }))
}

pub(super) fn inline_chunk(a: &Text, b: &Text, chunk: &Chunk) -> Option<InlineMergeChunk> {
    let ra = chunk.range(Side::A);
    let rb = chunk.range(Side::B);
    let (end_a, end_b) = (
        chunk.content_end(a, b, Side::A),
        chunk.content_end(b, a, Side::B),
    );
    let (first_a, last_a) = (a.line_at(ra.start)?.number, a.line_at(end_a)?.number);
    let (first_b, last_b) = (b.line_at(rb.start)?.number, b.line_at(end_b)?.number);
    let count = last_a - first_a + 1;
    if count >= 10 || last_b - first_b + 1 != count {
        return None;
    }
    let size = logical_units(a, ra.start..end_a)?;
    let budget = size.saturating_sub(count * 2);
    let mut used = 0;
    let mut deleted = Vec::new();
    let mut changed = Vec::new();
    for edit in chunk.absolute_changes() {
        if !line_endpoint(a, edit.a.start)
            || !line_endpoint(a, edit.a.end)
            || !line_endpoint(b, edit.b.start)
            || !line_endpoint(b, edit.b.end)
        {
            return None;
        }
        if !edit.a.is_empty() {
            let text = a.slice(edit.a.clone())?;
            if text.contains('\n') {
                return None;
            }
            // With no LF in the slice, there is no line ending to project.
            used += text.encode_utf16().count();
            deleted.push(InlineMergeDeletion {
                at: edit.b.start,
                original: edit.a,
            });
        }
        if !edit.b.is_empty() {
            changed.push(edit.b);
        }
    }
    if used >= budget {
        return None;
    }
    let lines = (first_b..=last_b)
        .map(|n| b.line(n).map(|line| line.range.start))
        .collect::<Option<_>>()?;
    Some(InlineMergeChunk {
        lines,
        deleted,
        changed,
    })
}

fn logical_units(text: &Text, range: Range<usize>) -> Option<usize> {
    let mut cursor = text.cursor_range(range.start, range.end)?;
    let mut units = 0;
    while let Some(part) = cursor.next() {
        // Count indexed line endings as one unit, but keep CR and LF content.
        units += if cursor.line_break() {
            1
        } else {
            part.encode_utf16().count()
        };
    }
    Some(units)
}

fn line_endpoint(text: &Text, at: usize) -> bool {
    text.is_char_boundary(at) && !text.splits_raw_crlf(at)
}
