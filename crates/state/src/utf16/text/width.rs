//! Width of V8 subject strings, separate from the units they contain. Long
//! slices share their source line's backing. A sparse mark in the unit rope
//! records this only when the retained piece has no other width witness.

use super::{Arc, EditError, Kind, Link, Node, Range, Text};

pub(super) use crate::text::subject_width::FlatWidth;
use crate::text::subject_width::SHARED_SLICE;

impl Node {
    fn has_width(&self, range: Range<usize>, include_marks: bool) -> bool {
        if !self.wide || range.is_empty() {
            return false;
        }
        if include_marks && range == (0..self.len) {
            return true;
        }
        match &self.kind {
            Kind::Leaf(leaf) => {
                if include_marks {
                    let first = leaf
                        .retained
                        .partition_point(|&p| usize::from(p) < range.start);
                    if leaf
                        .retained
                        .get(first)
                        .is_some_and(|&p| usize::from(p) < range.end)
                    {
                        return true;
                    }
                }
                leaf.units[range].iter().any(|&u| u > 0xff)
            }
            Kind::Branch(left, right) => {
                (range.start < left.len
                    && left.has_width(range.start..range.end.min(left.len), include_marks))
                    || (range.end > left.len
                        && right.has_width(
                            range.start.saturating_sub(left.len)..range.end - left.len,
                            include_marks,
                        ))
            }
        }
    }

    // Add one mark, or remove marks in a short copied piece. Never change a
    // shared node: retained snapshots must keep their original line backing.
    fn mark(self: &Arc<Self>, range: Range<usize>, add: bool) -> Arc<Self> {
        debug_assert!(!add || range.len() == 1);
        match &self.kind {
            Kind::Leaf(leaf) => {
                let from = leaf
                    .retained
                    .partition_point(|&p| usize::from(p) < range.start);
                let to = leaf
                    .retained
                    .partition_point(|&p| usize::from(p) < range.end);
                if !add && from == to {
                    return self.clone();
                }
                let mut marks = leaf.retained.to_vec();
                marks.splice(from..to, add.then_some(range.start as u16));
                Self::leaf(leaf.units.clone(), leaf.breaks.clone(), marks.into())
            }
            Kind::Branch(left, right) => {
                let a = if range.start < left.len {
                    left.mark(range.start..range.end.min(left.len), add)
                } else {
                    left.clone()
                };
                let b = if range.end > left.len {
                    right.mark(
                        range.start.saturating_sub(left.len)..range.end - left.len,
                        add,
                    )
                } else {
                    right.clone()
                };
                if Arc::ptr_eq(&a, left) && Arc::ptr_eq(&b, right) {
                    self.clone()
                } else {
                    Self::branch(a, b)
                }
            }
        }
    }
}

impl Text {
    fn bounds_at(&self, pos: usize) -> Range<usize> {
        let line = self.0.as_ref().map_or(0, |root| root.breaks_before(pos));
        self.line_start(line)..self.line_end(line)
    }

    pub(super) fn retain_slice_width(&self, piece: &mut Link, range: Range<usize>) {
        let Some(source) = self.0.as_ref().filter(|root| root.wide) else {
            return;
        };
        let Some(piece) = piece else { return };
        let mut retain = |line: Range<usize>| {
            let part = line.start.max(range.start)..line.end.min(range.end);
            if part == line || part.is_empty() {
                return;
            }
            let local = part.start - range.start..part.end - range.start;
            if part.len() < SHARED_SLICE {
                *piece = piece.mark(local, false);
            } else if !piece.has_width(local.clone(), true) && source.has_width(line.clone(), true)
            {
                // Mark the cut edge, not a distant leaf in the same line.
                let at = if part.start > line.start {
                    local.start
                } else {
                    local.end - 1
                };
                *piece = piece.mark(at..at + 1, true);
            }
        };
        if range.start > 0 {
            retain(self.bounds_at(range.start));
        }
        if range.end < self.len() {
            let end = self.bounds_at(range.end);
            if range.start == 0 || end.start > range.start {
                retain(end);
            }
        }
    }

    fn string_width(&self, range: Range<usize>) -> bool {
        let Some(root) = self
            .0
            .as_ref()
            .filter(|root| root.wide && !range.is_empty())
        else {
            return false;
        };
        let piece = |line: Range<usize>| {
            let part = line.start.max(range.start)..line.end.min(range.end);
            if part.len() >= SHARED_SLICE {
                root.has_width(line, true)
            } else {
                root.has_width(part, false)
            }
        };
        let first = self.bounds_at(range.start);
        if piece(first.clone()) {
            return true;
        }
        if first.end >= range.end {
            return false;
        }
        let last = self.bounds_at(range.end);
        root.has_width(first.end..last.start, true) || piece(last)
    }

    /// Whether the pinned V8 string for this slice has a two-byte backing.
    /// Slices use stored lines and LF separators. Width never changes units.
    #[doc(hidden)]
    pub fn slice_string_is_wide(&self, range: Range<usize>) -> Result<bool, EditError> {
        self.check_range(&range)?;
        Ok(self.string_width(range))
    }

    /// Request a pinned Search multiline window. Overlapping windows share a
    /// cached union on this logical document, including across cursor types.
    /// Only its bounds and width are retained; the cache owns no text.
    #[doc(hidden)]
    pub fn flattened_search_is_wide(&self, range: Range<usize>) -> Result<bool, EditError> {
        self.check_range(&range)?;
        let Some(root) = self.0.as_ref().filter(|root| root.wide) else {
            // No history on this immutable document can produce a wide window.
            return Ok(false);
        };
        let mut previous = self.1.cache().lock().expect("text width cache poisoned");
        Ok(previous.request(
            range.clone(),
            range.len() >= SHARED_SLICE,
            || root.has_width(range.clone(), false),
            |r| self.string_width(r),
        ))
    }
}
