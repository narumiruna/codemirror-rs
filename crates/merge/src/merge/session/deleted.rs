use std::ops::Range;

use crate::{ConfigurationError, EditorState, Text};

use super::{Chunk, Side, inline::inline_chunk, unified_merge_state};

const EDGE_ROWS: usize = 1_000;

/// Plaintext placement and paint data for one unified merge deletion widget.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergeDeletedBlock {
    /// UTF-8 byte position before which to show the widget in the editor.
    pub at: usize,
    /// Visible read-only rows from the original document. An empty list has no text to display.
    pub lines: Vec<MergeDeletedLine>,
    /// Control to show the hidden rows, if any.
    pub gap: Option<MergeDeletedGap>,
}

/// The expansion control between the two visible parts of a large deletion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergeDeletedGap {
    /// Insert the control before this zero-based index in [`MergeDeletedBlock::lines`].
    pub index: usize,
    /// One-based line numbers in the original document, with an exclusive end.
    pub original_lines: Range<usize>,
    /// Translated `$ more lines` phrase. Like upstream, it counts one more
    /// line than the number of hidden rows.
    pub label: String,
}

/// A row in a unified merge deletion widget.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergeDeletedLine {
    /// UTF-8 byte range in the original, excluding LF or CRLF. An empty range is a blank row.
    pub range: Range<usize>,
    /// Changed text spans within this row, in original document bytes.
    pub changed: Vec<Range<usize>>,
}

/// Plan a plaintext deletion widget for the current unified merge chunk.
/// Return `None` if there is no unified merge or no chunk at this index.
/// `highlight_changes` enables fine-grained spans. `allow_inline_diffs`
/// hides the block's rows if [`super::inline_merge_chunk`] can show them inline.
/// The anchor remains available for insertions and inline chunks. Use
/// [`super::UnifiedMerge::controls`] to get the separate accept and reject controls.
/// Blocks with more than 2,001 rows show the first and last 1,000 rows and an
/// expansion control. The gap uses whole original lines even when the block
/// starts after the beginning of the document. The plan does not render or
/// apply syntax highlighting.
pub fn unified_merge_deleted_block(
    state: &EditorState,
    index: usize,
    highlight_changes: bool,
    allow_inline_diffs: bool,
) -> Result<Option<MergeDeletedBlock>, ConfigurationError> {
    plan(state, index, highlight_changes, allow_inline_diffs, true)
}

/// Plan all rows for the current block, without a gap. Use this after the host
/// activates the expansion control. This query does not change editor state.
/// Pass the same options used for the initial block. An inline block still has
/// no rows. Read a new block after a document or configuration change.
pub fn unified_merge_expanded_deleted_block(
    state: &EditorState,
    index: usize,
    highlight_changes: bool,
    allow_inline_diffs: bool,
) -> Result<Option<MergeDeletedBlock>, ConfigurationError> {
    plan(state, index, highlight_changes, allow_inline_diffs, false)
}

fn plan(
    state: &EditorState,
    index: usize,
    highlight_changes: bool,
    allow_inline_diffs: bool,
    collapse: bool,
) -> Result<Option<MergeDeletedBlock>, ConfigurationError> {
    let Some(merge) = unified_merge_state(state)? else {
        return Ok(None);
    };
    let Some(chunk) = merge.chunks().get(index) else {
        return Ok(None);
    };
    let original = merge.original();
    let editor = state.text();
    let mut block = MergeDeletedBlock {
        at: chunk.range(Side::B).start,
        lines: Vec::new(),
        gap: None,
    };
    let range = chunk.range(Side::A);
    // A changed terminal empty line has the same byte range as an insertion
    // point, but the widget shows one blank row instead of no rows.
    if (range.is_empty() && chunk.terminal_line != Some(Side::A))
        || (allow_inline_diffs && inline_chunk(original, editor, chunk).is_some())
    {
        return Ok(Some(block));
    }
    let invalid = ConfigurationError::InvalidFieldData;
    let end = chunk.content_end(original, editor, Side::A);
    let first = original.line_at(range.start).ok_or(invalid)?.number;
    let last = original.line_at(end).ok_or(invalid)?.number;
    let visible = if collapse && last - first > EDGE_ROWS * 2 {
        let hidden = first + EDGE_ROWS..last + 1 - EDGE_ROWS;
        let visible = [first..hidden.start, hidden.end..last + 1];
        let count = (hidden.len() + 1).to_string();
        block.gap = Some(MergeDeletedGap {
            index: EDGE_ROWS,
            original_lines: hidden,
            label: state.phrase("$ more lines", &[&count]),
        });
        visible
    } else {
        [first..last + 1, 0..0]
    };
    block.lines = deleted_lines(original, chunk, highlight_changes, visible)?;
    Ok(Some(block))
}

fn deleted_lines(
    original: &Text,
    chunk: &Chunk,
    highlight_changes: bool,
    visible: [Range<usize>; 2],
) -> Result<Vec<MergeDeletedLine>, ConfigurationError> {
    let invalid = ConfigurationError::InvalidFieldData;
    let mut changes = chunk.absolute_changes().map(|change| change.a).peekable();
    let mut lines = Vec::new();
    for number in visible.into_iter().flatten() {
        let range = original.line(number).ok_or(invalid)?.range;
        let mut changed = Vec::new();
        if highlight_changes {
            while let Some(span) = changes.peek() {
                let start = range.start.max(span.start);
                let end = range.end.min(span.end);
                if start < end {
                    changed.push(start..end);
                }
                if span.end > range.end {
                    break;
                }
                changes.next();
            }
        }
        lines.push(MergeDeletedLine { range, changed });
    }
    Ok(lines)
}
