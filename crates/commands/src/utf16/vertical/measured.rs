//! Measured part of `moveVertically` from View 6.44.0. No offscreen column estimates.
//! See `docs/licenses/codemirror-view.txt` for the upstream MIT notice.

use codemirror_state::{
    Assoc,
    utf16::{EditorSelection, EditorState, SelectionRange},
};
use codemirror_view::view::ScrollRect;

/// All measurements must refer to the current layout, in the same client units.
/// Positions and hits are document offsets in UTF-16 units, not glyph indices.
pub trait MeasuredVerticalLayout {
    /// Full content bounds (not the scroller clip) and the measured text height.
    fn frame(&self) -> (ScrollRect, f64);
    /// Bounds of the caret on the requested side of a bidi or wrap boundary.
    fn caret(&mut self, pos: usize, side: Assoc) -> Option<ScrollRect>;
    /// Raw hit, without atomic skipping. Resolve native widget or row padding
    /// in the scan direction. Outside the document return its nearest edge.
    fn hit(&mut self, x: f64, y: f64, scan: Assoc) -> Option<(usize, Assoc)>;
}

/// Compute the raw step for [`super::VerticalGeometry::move_vertically`] from
/// caret rectangles and native hit tests. The command applies atomic ranges.
/// Keep the goal relative to the content's left edge. Clear it at a document
/// edge or after a hit outside the content. Without a measured starting caret
/// return `None`; do not substitute a character-width estimate. A hit inside
/// the content whose bounds are unavailable keeps its goal, as in the pin.
pub fn measured_vertical_step(
    state: &EditorState,
    start: SelectionRange,
    direction: Assoc,
    distance: Option<f64>,
    layout: &mut (impl MeasuredVerticalLayout + ?Sized),
) -> Option<SelectionRange> {
    measured_vertical_step_in(state.text().len(), start, direction, distance, layout)
}

/// Hit test against the current document length. This variant does not
/// require projecting the host's selection to checked offsets.
pub fn measured_vertical_step_in(
    length: usize,
    start: SelectionRange,
    direction: Assoc,
    distance: Option<f64>,
    layout: &mut (impl MeasuredVerticalLayout + ?Sized),
) -> Option<SelectionRange> {
    let down = direction == Assoc::After;
    if start.to() > length || distance.is_some_and(|d| !d.is_finite() || d < 0.) {
        return None;
    }
    if start.head() == if down { length } else { 0 } {
        return Some(EditorSelection::cursor(
            start.head(),
            start.assoc(),
            None,
            None,
        ));
    }
    let side = start.assoc().unwrap_or(if start.is_empty() {
        direction
    } else if start.head() == start.from() {
        Assoc::After
    } else {
        Assoc::Before
    });
    let (content, text_height) = layout.frame();
    let caret = layout.caret(start.head(), side)?;
    if !valid(content) || !valid(caret) || !(0.0..f64::from(i32::MAX) + 1.).contains(&text_height) {
        return None;
    }
    let goal = start.goal_column().unwrap_or(caret.left - content.left);
    let x = content.left + goal;
    if !x.is_finite() {
        return None;
    }
    let step = (text_height / 2.).floor();
    let sign = if down { 1. } else { -1. };
    let start_y = if down { caret.bottom } else { caret.top };
    let mut y = start_y + sign * distance.unwrap_or(step);
    while y.is_finite() {
        let (pos, side) = layout.hit(x, y, direction)?;
        if pos > length {
            return None;
        }
        let cursor = |goal| EditorSelection::cursor(pos, Some(side), None, goal);
        if (down && y > content.bottom) || (!down && y < content.top) {
            return Some(cursor(None));
        }
        let Some(bounds) = layout.caret(pos, side) else {
            return Some(cursor(Some(goal)));
        };
        if !valid(bounds) {
            return None;
        }
        let mid = f64::midpoint(bounds.top, bounds.bottom);
        if (down && mid > start_y) || (!down && mid < start_y) {
            return Some(cursor(Some(goal)));
        }
        let next = y + sign * step;
        if next == y {
            break;
        }
        y = next;
    }
    None
}

fn valid(rect: ScrollRect) -> bool {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    width.is_finite() && height.is_finite() && width >= 0. && height >= 0.
}
