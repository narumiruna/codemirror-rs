use std::{
    ops::Range,
    sync::{Arc, Weak},
};

use codemirror_state::{
    ConfigurationError,
    utf16::{EditorState, Text},
};

use super::{
    Side, Utf16Chunk, Utf16ChunkChange, unified_merge_state_utf16, utf16_inline::inline_chunk,
};

mod host;
mod mounted;
pub use host::{Utf16DeletionAction, Utf16DeletionHosts};
pub use mounted::{Utf16MountedDeletion, Utf16UnifiedWidget, Utf16UnifiedWidgets};

const EDGE_ROWS: usize = 1_000;

/// Plaintext placement and change spans for a UTF-16 unified deletion widget.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16MergeDeletedBlock {
    /// Position of the widget in the editor, in UTF-16 units.
    pub at: usize,
    /// Visible rows from the original. An insertion can have no rows.
    pub lines: Vec<Utf16MergeDeletedLine>,
    /// Expansion control between two parts of a large deletion.
    pub gap: Option<Utf16MergeDeletedGap>,
}

/// The expansion control for a large UTF-16 unified deletion widget.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16MergeDeletedGap {
    /// Insert the control before this zero-based index in [`Utf16MergeDeletedBlock::lines`].
    pub index: usize,
    /// Original UTF-16 range to show on expansion, clipped to the block's text.
    /// For a block after the start of the document, the pin can split a row or
    /// clip this range to empty.
    pub range: Range<usize>,
    /// Translated `$ more lines` phrase, in UTF-16 units. Its count is based on
    /// stored lines before clipping, not on the number of added visible rows.
    pub label: Vec<u16>,
}

/// One plaintext row of the deletion widget.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16MergeDeletedLine {
    /// Range in the original, in UTF-16 units. A stored break or a literal LF
    /// starts a new row and is not part of either row. Literal CR stays in the
    /// row. Read the units from [`super::Utf16UnifiedMerge::original`].
    pub range: Range<usize>,
    /// Changed text within this row, in original UTF-16 coordinates.
    pub changed: Vec<Range<usize>>,
}

/// Per-view expansion state for large UTF-16 unified deletion blocks.
///
/// Plan the visible blocks with one instance per view. When a chunk moves,
/// its relative change list identifies the same widget and preserves its gap,
/// translated label, and expansion. A rebuilt chunk with an equal list starts
/// folded with the current translation. This state does not keep old chunks or
/// change lists alive.
#[derive(Debug, Default)]
pub struct Utf16UnifiedMergeDeletionState {
    gaps: Vec<SavedGap>,
}

#[derive(Debug)]
struct SavedGap {
    key: Weak<Vec<Utf16ChunkChange>>,
    offsets: GapOffsets,
    label: Option<Vec<u16>>, // None after expansion.
}

impl Utf16UnifiedMergeDeletionState {
    /// Plan the widget and remember the gap offsets and label on first use.
    /// Keep a clone of the corresponding chunk for a subsequent call to [`Self::expand`].
    pub fn plan(
        &mut self,
        state: &EditorState,
        index: usize,
        highlight_changes: bool,
        allow_inline_diffs: bool,
    ) -> Result<Option<Utf16MergeDeletedBlock>, ConfigurationError> {
        plan(
            state,
            index,
            highlight_changes,
            allow_inline_diffs,
            |chunk, gap| {
                let saved = self.save_gap(state, chunk, gap);
                (saved.offsets, saved.label.clone())
            },
        )
    }

    /// Open the gap for the chunk associated with the widget when it was
    /// planned. Use the saved chunk and the current editor state, not a saved
    /// index or position. Return `false` if the chunk has no gap, was replaced,
    /// or is already expanded. Neither document nor the selection changes.
    pub fn expand(
        &mut self,
        state: &EditorState,
        chunk: &Utf16Chunk,
    ) -> Result<bool, ConfigurationError> {
        let Some(merge) = unified_merge_state_utf16(state)? else {
            return Ok(false);
        };
        let Some(current) = merge
            .chunks()
            .iter()
            .find(|current| current.shares_changes_with(chunk))
        else {
            return Ok(false);
        };
        let Some(mut gap) = gap_offsets(merge.original(), current) else {
            return Ok(false);
        };
        // An activation can also come from a stateless plan of the old chunk.
        let from = current.range(Side::A).start;
        let old_from = chunk.range(Side::A).start;
        gap.left_end = gap.left_end - from + old_from;
        gap.right_start = gap.right_start - from + old_from;
        let saved = self.save_gap(state, current, gap);
        Ok(saved.label.take().is_some())
    }

    fn save_gap(
        &mut self,
        state: &EditorState,
        chunk: &Utf16Chunk,
        offsets: GapOffsets,
    ) -> &mut SavedGap {
        let key = Arc::as_ptr(chunk.change_list());
        let index =
            if let Some(index) = self.gaps.iter().position(|saved| saved.key.as_ptr() == key) {
                index
            } else {
                self.gaps.retain(|saved| saved.key.strong_count() != 0);
                self.gaps.push(SavedGap {
                    key: Arc::downgrade(chunk.change_list()),
                    offsets,
                    label: Some(offsets.label(state)),
                });
                self.gaps.len() - 1
            };
        &mut self.gaps[index]
    }
}

/// Plan the pinned 6.13.0 plaintext deletion widget for the current chunk.
/// Return `None` if there is no unified merge or no chunk at this index.
/// `highlight_changes` enables fine-grained change spans. With
/// `allow_inline_diffs`, eligible chunks keep their block anchor but show no
/// rows there. Get the inline rows and spans with [`super::inline_merge_chunk_utf16`].
/// Return [`ConfigurationError::InvalidFieldData`] if the original effects left
/// the deleted text range outside the stored original.
/// This plan does not add syntax highlighting or controls.
/// A block with more than 2,001 stored lines has a gap. Use
/// [`Utf16UnifiedMergeDeletionState`] to keep expansion across edits.
pub fn unified_merge_deleted_block_utf16(
    state: &EditorState,
    index: usize,
    highlight_changes: bool,
    allow_inline_diffs: bool,
) -> Result<Option<Utf16MergeDeletedBlock>, ConfigurationError> {
    plan(
        state,
        index,
        highlight_changes,
        allow_inline_diffs,
        |_, gap| (gap, Some(gap.label(state))),
    )
}

/// Plan the current widget as it appears after a click on its gap control.
/// This does not save the activation or dispatch a transaction.
pub fn unified_merge_expanded_deleted_block_utf16(
    state: &EditorState,
    index: usize,
    highlight_changes: bool,
    allow_inline_diffs: bool,
) -> Result<Option<Utf16MergeDeletedBlock>, ConfigurationError> {
    plan(
        state,
        index,
        highlight_changes,
        allow_inline_diffs,
        |_, gap| (gap, None),
    )
}

#[derive(Clone, Copy, Debug)]
struct GapOffsets {
    left_end: usize,
    right_start: usize,
    count: usize,
}

impl GapOffsets {
    fn inner(self) -> Range<usize> {
        self.left_end + 1..self.right_start - 1
    }

    fn label(self, state: &EditorState) -> Vec<u16> {
        let count: Vec<u16> = self.count.to_string().encode_utf16().collect();
        let phrase: Vec<u16> = "$ more lines".encode_utf16().collect();
        state.phrase(&phrase, &[&count])
    }
}

fn gap_offsets(original: &Text, chunk: &Utf16Chunk) -> Option<GapOffsets> {
    let first = original.line_at(chunk.range(Side::A).start)?.number;
    let last = original.line_at(chunk.end(Side::A))?.number;
    if last - first <= EDGE_ROWS * 2 {
        return None;
    }
    // The pin uses absolute positions as offsets in the chunk-local text.
    Some(GapOffsets {
        left_end: original.line(first + EDGE_ROWS - 1)?.range.end,
        right_start: original.line(last + 1 - EDGE_ROWS)?.range.start,
        count: last - first - (EDGE_ROWS - 1) * 2,
    })
}

fn plan(
    state: &EditorState,
    index: usize,
    highlight_changes: bool,
    allow_inline_diffs: bool,
    gap_plan: impl FnOnce(&Utf16Chunk, GapOffsets) -> (GapOffsets, Option<Vec<u16>>),
) -> Result<Option<Utf16MergeDeletedBlock>, ConfigurationError> {
    let Some(merge) = unified_merge_state_utf16(state)? else {
        return Ok(None);
    };
    let Some(chunk) = merge.chunks().get(index) else {
        return Ok(None);
    };
    let original = merge.original();
    let hide = (allow_inline_diffs || merge.config().allow_inline_diffs.unwrap_or(false))
        && inline_chunk(original, state.text(), chunk).is_some();
    let highlight_changes = highlight_changes && merge.config().highlight_changes.unwrap_or(true);
    deleted_rows(original, chunk, highlight_changes, hide, |gap| {
        gap_plan(chunk, gap)
    })
    .map(Some)
}

fn deleted_rows(
    original: &Text,
    chunk: &Utf16Chunk,
    highlight_changes: bool,
    hide: bool,
    gap_plan: impl FnOnce(GapOffsets) -> (GapOffsets, Option<Vec<u16>>),
) -> Result<Utf16MergeDeletedBlock, ConfigurationError> {
    let mut block = Utf16MergeDeletedBlock {
        at: chunk.range(Side::B).start,
        lines: Vec::new(),
        gap: None,
    };
    let range = chunk.range(Side::A);
    if range.is_empty() || hide {
        return Ok(block);
    }
    let end = chunk.end(Side::A);
    if end > original.len() {
        return Err(ConfigurationError::InvalidFieldData);
    }
    let mut rows = DeletedRows {
        original,
        from: range.start,
        len: end - range.start,
        changes: if highlight_changes {
            chunk.changes()
        } else {
            &[]
        },
        inside: false,
    };
    if let Some(gap) = gap_offsets(original, chunk) {
        let (gap, label) = gap_plan(gap);
        rows.add(0..gap.left_end, &mut block.lines);
        let index = block.lines.len();
        rows.add(gap.right_start..rows.len, &mut block.lines);
        if let Some(label) = label {
            block.gap = Some(Utf16MergeDeletedGap {
                index,
                range: rows.clip(gap.inner()),
                label,
            });
        } else {
            // The click inserts the middle rows only after the right edge has
            // advanced the change cursor. It does not paint the text afresh.
            let mut middle = Vec::new();
            rows.add(gap.inner(), &mut middle);
            block.lines.splice(index..index, middle);
        }
    } else {
        rows.add(0..rows.len, &mut block.lines);
    }
    Ok(block)
}

struct DeletedRows<'a> {
    original: &'a Text,
    from: usize,
    len: usize,
    changes: &'a [Utf16ChunkChange],
    inside: bool,
}

impl DeletedRows<'_> {
    fn clip(&self, range: Range<usize>) -> Range<usize> {
        let start = range.start.min(self.len);
        self.from + start..self.from + range.end.clamp(start, self.len)
    }

    fn add(&mut self, range: Range<usize>, lines: &mut Vec<Utf16MergeDeletedLine>) {
        let units = self
            .original
            .iter_units(self.clip(range.clone()))
            .expect("clipped deletion text");
        let mut start = range.start;
        for (offset, unit) in units.enumerate() {
            if unit == u16::from(b'\n') {
                let end = range.start + offset;
                self.add_row(start..end, lines);
                start = end + 1;
            }
        }
        self.add_row(start..range.end, lines);
    }

    fn add_row(&mut self, range: Range<usize>, lines: &mut Vec<Utf16MergeDeletedLine>) {
        let mut changed = Vec::new();
        let mut at = range.start;
        // Skip an empty row without moving the change cursor, just as the pin
        // consumes LF before checking whether the next mark starts or ends.
        while at < range.end {
            let bound = self.changes.first().map(|change| {
                let point = if self.inside {
                    change.a.end
                } else {
                    change.a.start
                };
                point.max(0) as usize
            });
            let end = bound.unwrap_or(range.end).min(range.end);
            if self.inside && at < end {
                let span = self.clip(at..end);
                if !span.is_empty() {
                    changed.push(span);
                }
            }
            if bound.is_none_or(|bound| bound > range.end) {
                break;
            }
            if self.inside {
                self.changes = &self.changes[1..];
            }
            self.inside = !self.inside;
            at = at.max(end);
        }
        lines.push(Utf16MergeDeletedLine {
            range: self.clip(range),
            changed,
        });
    }
}
