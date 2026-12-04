use std::{
    ops::Range,
    sync::{Arc, Weak},
};

use crate::{ConfigurationError, EditorState, Text, merge::DiffChange};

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
    /// line than the number of hidden original lines.
    pub label: String,
}

/// A row in a unified merge deletion widget.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergeDeletedLine {
    /// UTF-8 byte range in the original. Excludes recorded line endings and
    /// content LF, but keeps content CR. An empty range is a blank row.
    pub range: Range<usize>,
    /// Changed text spans within this row, in original document bytes.
    pub changed: Vec<Range<usize>>,
}

/// Expansion state for the deletion widgets in one unified merge view.
///
/// Keep one instance per view. As in the pinned deletion widget, opening a
/// gap does not dispatch an editor transaction. Expansion stays with the
/// chunk's relative change list, even if its index or byte positions move.
/// A rebuild with an equal but distinct list starts collapsed again. This
/// state does not keep old chunks or their changes alive.
#[derive(Debug, Default)]
pub struct UnifiedMergeDeletionState {
    expanded: Vec<Weak<Vec<DiffChange>>>,
}

impl UnifiedMergeDeletionState {
    /// Plan the current widget, using its saved expansion state. The options
    /// and byte coordinates are the same as in [`unified_merge_deleted_block`].
    /// For a plan with a gap, save a clone of the chunk at `index` from
    /// [`super::UnifiedMerge::chunks`] for the call to [`Self::expand`].
    pub fn plan(
        &self,
        state: &EditorState,
        index: usize,
        highlight_changes: bool,
        allow_inline_diffs: bool,
    ) -> Result<Option<MergeDeletedBlock>, ConfigurationError> {
        plan(
            state,
            index,
            highlight_changes,
            allow_inline_diffs,
            |chunk| self.is_expanded(chunk),
        )
    }

    /// Open the gap for the chunk associated with the widget when it was
    /// planned. Pass that chunk and the current editor state, not a saved index
    /// or byte position. Return `false` if the chunk was replaced, has no gap,
    /// or is already expanded. Neither document nor the selection changes.
    pub fn expand(
        &mut self,
        state: &EditorState,
        chunk: &Chunk,
    ) -> Result<bool, ConfigurationError> {
        let Some(merge) = unified_merge_state(state)? else {
            return Ok(false);
        };
        let Some(current) = merge
            .chunks()
            .iter()
            .find(|current| current.shares_changes_with(chunk))
        else {
            return Ok(false);
        };
        let (first, last) = deleted_line_bounds(merge.original(), state.text(), current)?;
        if !has_gap(first, last) || self.is_expanded(current) {
            return Ok(false);
        }
        self.expanded.retain(|key| key.strong_count() != 0);
        self.expanded.push(Arc::downgrade(&current.changes));
        Ok(true)
    }

    fn is_expanded(&self, chunk: &Chunk) -> bool {
        self.expanded
            .iter()
            .any(|key| key.as_ptr() == Arc::as_ptr(&chunk.changes))
    }
}

/// Plan a plaintext deletion widget for the current unified merge chunk.
/// Return `None` if there is no unified merge or no chunk at this index.
/// `highlight_changes` enables fine-grained spans. `allow_inline_diffs`
/// hides the block's rows if [`super::inline_merge_chunk`] can show them inline.
/// The anchor remains available for insertions and inline chunks. Use
/// [`super::UnifiedMerge::controls`] to get the separate accept and reject controls.
/// Content LF also starts a new widget row, without changing the original's
/// line count. Blocks with more than 2,001 original lines show the first and
/// last 1,000 original lines and an expansion control. The gap uses whole
/// original lines even when the block starts after the beginning of the document.
/// Use [`UnifiedMergeDeletionState`] to save gap activations. The plan does not
/// render or apply syntax highlighting.
pub fn unified_merge_deleted_block(
    state: &EditorState,
    index: usize,
    highlight_changes: bool,
    allow_inline_diffs: bool,
) -> Result<Option<MergeDeletedBlock>, ConfigurationError> {
    plan(state, index, highlight_changes, allow_inline_diffs, |_| {
        false
    })
}

/// Plan all rows for the current block, without a gap or saved state.
/// This query does not change editor state.
/// Pass the same options used for the initial block. An inline block still has
/// no rows. Read a new block after a document or configuration change.
pub fn unified_merge_expanded_deleted_block(
    state: &EditorState,
    index: usize,
    highlight_changes: bool,
    allow_inline_diffs: bool,
) -> Result<Option<MergeDeletedBlock>, ConfigurationError> {
    plan(state, index, highlight_changes, allow_inline_diffs, |_| {
        true
    })
}

fn plan(
    state: &EditorState,
    index: usize,
    highlight_changes: bool,
    allow_inline_diffs: bool,
    is_expanded: impl FnOnce(&Chunk) -> bool,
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
    let (first, last) = deleted_line_bounds(original, editor, chunk)?;
    let visible = if has_gap(first, last) && !is_expanded(chunk) {
        let hidden = first + EDGE_ROWS..last + 1 - EDGE_ROWS;
        let visible = [first..hidden.start, hidden.end..last + 1];
        let count = (hidden.len() + 1).to_string();
        block.gap = Some(MergeDeletedGap {
            index: 0,
            original_lines: hidden,
            label: state.phrase("$ more lines", &[&count]),
        });
        visible
    } else {
        [first..last + 1, 0..0]
    };
    fill_deleted_lines(&mut block, original, chunk, highlight_changes, visible)?;
    Ok(Some(block))
}

fn deleted_line_bounds(
    original: &Text,
    editor: &Text,
    chunk: &Chunk,
) -> Result<(usize, usize), ConfigurationError> {
    let invalid = ConfigurationError::InvalidFieldData;
    let first = original
        .line_at(chunk.range(Side::A).start)
        .ok_or(invalid)?;
    let last = original
        .line_at(chunk.content_end(original, editor, Side::A))
        .ok_or(invalid)?;
    Ok((first.number, last.number))
}

fn has_gap(first: usize, last: usize) -> bool {
    last - first > EDGE_ROWS * 2
}

fn fill_deleted_lines(
    block: &mut MergeDeletedBlock,
    original: &Text,
    chunk: &Chunk,
    highlight_changes: bool,
    visible: [Range<usize>; 2],
) -> Result<(), ConfigurationError> {
    let invalid = ConfigurationError::InvalidFieldData;
    let mut changes = chunk.absolute_changes().map(|change| change.a).peekable();
    for (group, numbers) in visible.into_iter().enumerate() {
        if group == 1
            && let Some(gap) = &mut block.gap
        {
            gap.index = block.lines.len();
        }
        for number in numbers {
            let line = original.line(number).ok_or(invalid)?;
            let text = original.slice(line.range.clone()).ok_or(invalid)?;
            let mut from = line.range.start;
            // The pinned widget splits the displayed string on LF, including
            // LF inside a recorded line. Recorded CRLF has already been excluded.
            for row in text.split('\n') {
                let to = from + row.len();
                let mut changed = Vec::new();
                if highlight_changes {
                    while let Some(span) = changes.peek() {
                        let start = from.max(span.start);
                        let end = to.min(span.end);
                        if start < end {
                            changed.push(start..end);
                        }
                        if span.end > to {
                            break;
                        }
                        changes.next();
                    }
                }
                block.lines.push(MergeDeletedLine {
                    range: from..to,
                    changed,
                });
                from = to + 1;
            }
        }
    }
    Ok(())
}
