//! Host-neutral cursor movement from CodeMirror view 6.44.0.
//! See `docs/licenses/codemirror-view.txt` for the upstream MIT notice.

mod coordinates;
mod line_boundary;

pub use coordinates::{
    HitTestBlock, HitTestBlockKind, HitTestGeometry, HitTestMetrics, pos_at_coords,
};
pub use line_boundary::{
    LineBoundaryBlock, LineBoundaryBlockKind, LineBoundaryGeometry, move_to_line_boundary,
};

use std::ops::Range;

use crate::{Assoc, EditorSelection, SelectionRange, Text};

use super::ScrollRect;

/// The line block used to estimate an unmeasured caret. It can include text
/// hidden by replacements. Its vertical edges include the host's document
/// origin and padding, in the same coordinates as [`VerticalGeometry::content_bounds`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VerticalLineBlock {
    pub from: usize,
    pub top: f64,
    pub bottom: f64,
}

/// A caret returned by the host's raw hit test.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerticalHit {
    pub position: usize,
    pub assoc: Assoc,
}

/// Read-only measurements for the current document snapshot. Use one client
/// coordinate space and UTF-8 byte offsets for all queries.
pub trait VerticalGeometry {
    /// Full content bounds, not the visible viewport or the scroller clip.
    fn content_bounds(&self) -> ScrollRect;

    /// Height of the text, not the line block. Its integer part must fit in
    /// a nonnegative signed 32-bit integer, as used by the pinned scan step.
    fn text_height(&self) -> f64;

    /// Used only to estimate a horizontal position without caret bounds.
    fn default_character_width(&self) -> f64;

    /// A caret at the requested side of a wrap or bidi boundary. Return `None`
    /// when bounds are not available, for example outside the measured area.
    fn coords_at(&self, position: usize, assoc: Assoc) -> Option<ScrollRect>;

    /// Find the line block containing the position when caret bounds are missing.
    fn line_block_at(&self, position: usize) -> Option<VerticalLineBlock>;

    /// Find a caret at or near the point. `Before` scans up; `After` scans down.
    /// The host resolves wraps, bidi, widgets, and padding, and can estimate
    /// positions outside the measured area. At document edges, report the
    /// nearest caret. Do not skip atomic ranges here. See [`pos_at_coords`]
    /// for block selection, padding scans, and offscreen estimates.
    fn hit_test(&self, x: f64, y: f64, scan: Assoc) -> Option<VerticalHit>;

    /// Atomic ranges for this snapshot. Only the interior of a range is
    /// atomic. Overlaps are allowed; the input does not need to be sorted.
    fn atomic_ranges(&self) -> &[Range<usize>] {
        &[]
    }
}

/// Project a cursor down (`forward`) or up without changing the selection.
/// `distance` is nonnegative and in client units. With `None`, start half a
/// text height away (rounded down). Repeat in steps of the same half height
/// until the hit's caret midpoint passes the original caret's top edge (up)
/// or bottom edge (down). Retain the horizontal goal, relative to the
/// content's left edge, even if a short row clamps the hit.
///
/// A hit beyond the content bounds in the scan direction clears the goal, as
/// does starting at the corresponding document edge or jumping out of an
/// atomic range. The jump follows the logical direction from the starting
/// head to the hit, not the vertical direction. An in-bounds hit with no
/// measurable caret keeps the goal unless it makes this jump.
/// Return `None` for invalid positions, distances, or geometry, a missing
/// required block or hit, or a scan that cannot advance. The host supplies
/// layout and applies the returned cursor; this does not dispatch or scroll.
/// Native logical breaks are LF and CRLF. In estimated columns, CRLF counts
/// as one unit and other text uses UTF-16 lengths, as in the pinned editor.
pub fn move_vertically(
    text: &Text,
    start: SelectionRange,
    forward: bool,
    distance: Option<f64>,
    geometry: &(impl VerticalGeometry + ?Sized),
) -> Option<SelectionRange> {
    if !text.is_valid_range(start.range())
        || distance.is_some_and(|distance| !distance.is_finite() || distance < 0.0)
    {
        return None;
    }
    let start_pos = start.head();
    let edge = if forward { text.len() } else { 0 };
    let cursor = if start_pos == edge {
        EditorSelection::cursor(start_pos, start.assoc(), None, None)
    } else {
        project(text, start, forward, distance, geometry)?
    };
    skip_atoms(text, start_pos, cursor, geometry.atomic_ranges())
}

fn project(
    text: &Text,
    start: SelectionRange,
    forward: bool,
    distance: Option<f64>,
    geometry: &(impl VerticalGeometry + ?Sized),
) -> Option<SelectionRange> {
    let bounds = geometry.content_bounds();
    if !bounds.is_valid() {
        return None;
    }
    let pos = start.head();
    let assoc = start.assoc().unwrap_or_else(|| {
        let after = if start.is_empty() {
            forward
        } else {
            pos == start.range().start
        };
        if after { Assoc::After } else { Assoc::Before }
    });
    let (goal, start_y) = if let Some(rect) = geometry.coords_at(pos, assoc) {
        if !rect.is_valid() {
            return None;
        }
        (
            start.goal_column().unwrap_or(rect.left - bounds.left),
            if forward { rect.bottom } else { rect.top },
        )
    } else {
        let block = geometry.line_block_at(pos)?;
        if !block.top.is_finite()
            || !block.bottom.is_finite()
            || block.top > block.bottom
            || !text.is_valid_range(block.from..pos)
        {
            return None;
        }
        let goal = match start.goal_column() {
            Some(goal) => goal,
            None => {
                let width = geometry.default_character_width();
                if !width.is_finite() || width < 0.0 {
                    return None;
                }
                let units: usize = text
                    .iter_range(block.from..pos)?
                    .map(|chunk| {
                        if chunk == "\r\n" {
                            1
                        } else {
                            chunk.encode_utf16().count()
                        }
                    })
                    .sum();
                (width * units as f64).min(bounds.right - bounds.left)
            }
        };
        (goal, if forward { block.bottom } else { block.top })
    };

    let x = bounds.left + goal;
    let height = geometry.text_height();
    if !x.is_finite() || !(0.0..f64::from(i32::MAX) + 1.0).contains(&height) {
        return None;
    }
    let step = (height / 2.0).floor();
    let distance = distance.unwrap_or(step);
    let scan_direction = if forward { Assoc::After } else { Assoc::Before };
    let sign = if forward { 1.0 } else { -1.0 };
    let mut scan = 0.0;
    let mut previous_y = None;
    loop {
        let y = start_y + (distance + scan) * sign;
        if !y.is_finite()
            || previous_y.is_some_and(|prev| if forward { y <= prev } else { y >= prev })
        {
            return None;
        }
        let hit = geometry.hit_test(x, y, scan_direction)?;
        if !text.is_char_boundary(hit.position) {
            return None;
        }
        let outside = if forward {
            y > bounds.bottom
        } else {
            y < bounds.top
        };
        let hit_cursor = |goal| EditorSelection::cursor(hit.position, Some(hit.assoc), None, goal);
        if outside {
            return Some(hit_cursor(None));
        }
        let Some(rect) = geometry.coords_at(hit.position, hit.assoc) else {
            return Some(hit_cursor(Some(goal)));
        };
        if !rect.is_valid() {
            return None;
        }
        let mid = (rect.top + rect.bottom) / 2.0;
        if !mid.is_finite() {
            return None;
        }
        if if forward {
            mid > start_y
        } else {
            mid < start_y
        } {
            return Some(hit_cursor(Some(goal)));
        }
        previous_y = Some(y);
        scan += step;
    }
}

fn skip_atoms(
    text: &Text,
    start: usize,
    hit: SelectionRange,
    atoms: &[Range<usize>],
) -> Option<SelectionRange> {
    if atoms
        .iter()
        .any(|range| !text.is_valid_range(range.clone()))
    {
        return None;
    }
    let target = hit.head();
    let backward = start > target;
    let pos = skip_atomic_ranges(atoms, target, backward);
    Some(if pos == target {
        hit
    } else {
        let assoc = if backward {
            Assoc::After
        } else {
            Assoc::Before
        };
        EditorSelection::cursor(pos, Some(assoc), None, None)
    })
}

/// Traverse checked ranges with a fixed bias. Repeated visits produce the
/// same outside edge regardless of the order or original grouping.
pub(super) fn skip_atomic_ranges(atoms: &[Range<usize>], mut pos: usize, backward: bool) -> usize {
    loop {
        let previous = pos;
        for range in atoms {
            if range.start < pos && pos < range.end {
                pos = if backward { range.start } else { range.end };
            }
        }
        if pos == previous {
            return pos;
        }
    }
}
