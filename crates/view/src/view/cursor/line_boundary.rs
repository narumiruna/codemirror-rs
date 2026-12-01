//! Host-neutral line boundary movement from CodeMirror view 6.44.0.
//! See `docs/licenses/codemirror-view.txt` for the upstream MIT notice.

use std::ops::Range;

use crate::{Assoc, EditorSelection, SelectionRange, Text};

use super::super::{ScrollRect, bidi::Direction};

/// A rendered line block. Its UTF-8 byte range can include text hidden by a
/// replacement. Both endpoints can be used as caret positions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LineBoundaryBlock {
    pub range: Range<usize>,
    pub kind: LineBoundaryBlockKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LineBoundaryBlockKind {
    /// Text that can wrap or be broken into rows by inline widgets.
    Text { widget_line_breaks: bool },
    /// A block widget, not a text row.
    Widget,
    /// A group of text and widget blocks, ordered by their start positions.
    Composite(Vec<LineBoundaryBlock>),
}

/// Measurements for one document snapshot, using the same client coordinate
/// space for rectangles and hits. The host decides which content is measured.
pub trait LineBoundaryGeometry {
    /// Return the block or group whose range contains the head (including its edges).
    fn line_block_at(&self, position: usize) -> Option<LineBoundaryBlock>;

    fn line_wrapping(&self) -> bool;

    /// Get caret bounds on the side after this UTF-8 byte position.
    /// Return `None` if the caret is not measured.
    fn coords_at(&self, position: usize) -> Option<ScrollRect>;

    /// Bounds of the outer editor, not the content or the scroller.
    fn editor_bounds(&self) -> ScrollRect;

    /// Base direction at the chosen text block's start.
    fn text_direction_at(&self, position: usize) -> Direction;

    /// Precisely hit-test this client point. Return the byte offset and side,
    /// or `None` if the host cannot place a caret at this point.
    fn hit_test(&self, x: f64, y: f64) -> Option<(usize, Assoc)>;
}

/// Move to the start (`forward = false`) or end of the head's line block.
/// In a group, use the block containing the head, preferring text and the
/// associated side at shared edges. Without an association, prefer preceding text.
///
/// With `include_wrap`, a text block can move to a wrapped row edge. Use the
/// row of the preceding character when the head is associated before and is
/// not at the block start. Query that character at its UTF-8 start, treating
/// CRLF as one break. Hit the editor edge in the block's base direction.
/// If coordinates or a precise hit are missing, use the block endpoint.
///
/// The returned caret has no bidi level or horizontal goal. This does not
/// skip atomic ranges, dispatch, or scroll. Return `None` for a missing block
/// or invalid input, chosen block, rectangle, or hit.
pub fn move_to_line_boundary(
    text: &Text,
    start: SelectionRange,
    forward: bool,
    include_wrap: bool,
    geometry: &(impl LineBoundaryGeometry + ?Sized),
) -> Option<SelectionRange> {
    if !text.is_valid_range(start.range()) {
        return None;
    }
    let head = start.head();
    let parent = geometry.line_block_at(head)?;
    let valid = |block: &LineBoundaryBlock| {
        (block.range.start..=block.range.end).contains(&head)
            && text.is_valid_range(block.range.clone())
    };
    if !valid(&parent) {
        return None;
    }
    let block = block_at(&parent, head, start.assoc().unwrap_or(Assoc::Before));
    if !valid(block) {
        return None;
    }
    let from = block.range.start;
    if include_wrap
        && let LineBoundaryBlockKind::Text { widget_line_breaks } = block.kind
        && (geometry.line_wrapping() || widget_line_breaks)
    {
        let probe = if start.assoc() == Some(Assoc::Before) && head > from {
            previous_character(text, head)
        } else {
            head
        };
        if let Some(coords) = geometry.coords_at(probe) {
            if !coords.is_valid() {
                return None;
            }
            let bounds = geometry.editor_bounds();
            if !bounds.is_valid() {
                return None;
            }
            let ltr = geometry.text_direction_at(from) == Direction::Ltr;
            let x = if forward == ltr {
                bounds.right - 1.0
            } else {
                bounds.left + 1.0
            };
            let y = (coords.top + coords.bottom) / 2.0;
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            if let Some((pos, assoc)) = geometry.hit_test(x, y) {
                return text
                    .is_char_boundary(pos)
                    .then(|| EditorSelection::cursor(pos, Some(assoc), None, None));
            }
        }
    }
    let (pos, assoc) = if forward {
        (block.range.end, Assoc::After)
    } else {
        (from, Assoc::Before)
    };
    Some(EditorSelection::cursor(pos, Some(assoc), None, None))
}

fn block_at(parent: &LineBoundaryBlock, head: usize, side: Assoc) -> &LineBoundaryBlock {
    let LineBoundaryBlockKind::Composite(parts) = &parent.kind else {
        return parent;
    };
    let mut best: Option<&LineBoundaryBlock> = None;
    for part in parts {
        let range = &part.range;
        if range.start > head {
            break;
        }
        if range.end < head {
            continue;
        }
        if range.start < head && head < range.end {
            return part;
        }
        if best.is_none_or(|prior| {
            matches!(part.kind, LineBoundaryBlockKind::Text { .. })
                && (!matches!(prior.kind, LineBoundaryBlockKind::Text { .. })
                    || if side == Assoc::Before {
                        range.start < head
                    } else {
                        range.end > head
                    })
        }) {
            best = Some(part);
        }
    }
    best.unwrap_or(parent)
}

fn previous_character(text: &Text, position: usize) -> usize {
    let mut prev = position - 1;
    while !text.is_char_boundary(prev) {
        prev -= 1;
    }
    if let Some(before) = prev.checked_sub(1)
        && text
            .iter_range(before..position)
            .is_some_and(|mut chunks| chunks.next() == Some("\r\n"))
    {
        return before;
    }
    prev
}
