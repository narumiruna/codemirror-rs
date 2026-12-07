//! Headless draft paint for block-style lossless unified merge chunks.

use std::ops::Range;

use crate::{
    ConfigurationError,
    utf16::{EditorState, Text},
};

use super::{Side, Utf16Chunk, unified_merge_state_utf16, utf16_inline::inline_chunk};

/// Draft paint for one changed block in lossless unified merge.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16UnifiedMergeBlockPaint {
    /// Draft line starts to mark in the body and gutter, in UTF-16 units.
    pub lines: Vec<usize>,
    /// The whole changed draft block. A virtual chunk end is clipped to EOF.
    pub inserted: Range<usize>,
    /// Fine-grained spans within the stored draft lines. Excludes stored
    /// breaks, but can include literal LF and CR in a line's content.
    pub changed: Vec<Range<usize>>,
}

/// Plan draft paint for one unified merge chunk. No draft paint is needed if
/// the draft side is empty. A changed final blank line can have an empty
/// `inserted` range and still has a line marker. `highlight_changes` controls
/// only the fine-grained spans. If `allow_inline_diffs` is true, decline chunks
/// that use [`super::inline_merge_chunk_utf16`] instead. Widget paint and the
/// viewport are separate. This query does not render or edit either document.
pub fn unified_merge_block_paint_utf16(
    state: &EditorState,
    index: usize,
    highlight_changes: bool,
    allow_inline_diffs: bool,
) -> Result<Option<Utf16UnifiedMergeBlockPaint>, ConfigurationError> {
    let Some(merge) = unified_merge_state_utf16(state)? else {
        return Ok(None);
    };
    let Some(chunk) = merge.chunks().get(index) else {
        return Ok(None);
    };
    let draft = state.text();
    let allow_inline_diffs =
        allow_inline_diffs || merge.config().allow_inline_diffs.unwrap_or(false);
    let highlight_changes = highlight_changes && merge.config().highlight_changes.unwrap_or(true);
    if chunk.range(Side::B).is_empty()
        || allow_inline_diffs && inline_chunk(merge.original(), draft, chunk).is_some()
    {
        return Ok(None);
    }
    block_paint(draft, chunk, highlight_changes).map(Some)
}

fn block_paint(
    draft: &Text,
    chunk: &Utf16Chunk,
    highlight_changes: bool,
) -> Result<Utf16UnifiedMergeBlockPaint, ConfigurationError> {
    let invalid = ConfigurationError::InvalidFieldData;
    let range = chunk.range(Side::B);
    let content_end = chunk.end(Side::B);
    let first = draft.line_at(range.start).ok_or(invalid)?.number;
    let last = draft.line_at(content_end).ok_or(invalid)?.number;
    let mut lines = Vec::new();
    let mut changed = Vec::new();
    let mut spans = chunk.absolute_changes().map(|change| change.b).peekable();
    for number in first..=last {
        let line = draft.line(number).ok_or(invalid)?.range;
        lines.push(line.start);
        if highlight_changes {
            let from = line.start.max(range.start);
            let to = line.end.min(content_end);
            while let Some(span) = spans.peek() {
                let start = from.max(span.start);
                let end = to.min(span.end);
                if start < end {
                    changed.push(start..end);
                }
                if span.end >= to {
                    break;
                }
                spans.next();
            }
        }
    }
    Ok(Utf16UnifiedMergeBlockPaint {
        lines,
        inserted: range.start..range.end.min(draft.len()),
        changed,
    })
}
