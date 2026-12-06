use std::{collections::HashSet, sync::LazyLock};

use codemirror_state::{
    Assoc, EditError, Transaction,
    utf16::{
        ChangeSet, EditorSelection, EditorState, EffectMapping, SelectionRange, StateEffectType,
        TransactionPlan,
    },
};

use super::motion_atoms::MotionAtoms;
use super::{move_selection, move_selection_with_assoc, plan_with_selection};

/// Viewport sizes in the host's layout units. Use the greatest top and
/// bottom margins from the installed scroll-margin providers, or zero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageViewport {
    pub client_height: f64,
    pub scroll_height: f64,
    pub window_height: f64,
    pub default_line_height: f64,
    pub margin_top: f64,
    pub margin_bottom: f64,
}

impl PageViewport {
    fn distance(self) -> Result<(f64, bool), EditError> {
        if [
            self.client_height,
            self.scroll_height,
            self.window_height,
            self.default_line_height,
            self.margin_top,
            self.margin_bottom,
        ]
        .into_iter()
        .any(|value| !value.is_finite() || value < 0.0)
        {
            return Err(EditError::InvalidRange);
        }
        let self_scroll = self.client_height < self.scroll_height - 2.0;
        let height = if self_scroll {
            self.client_height - self.margin_top - self.margin_bottom
        } else {
            self.window_height
        };
        Ok((self.default_line_height.max(height - 5.0), self_scroll))
    }
}

/// Bounds of the old main caret and the editor's own scroller. Report them
/// in the same coordinate system, before applying scroll margins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageScrollGeometry {
    pub scroll_top: f64,
    pub scroll_bottom: f64,
    pub caret_top: f64,
    pub caret_bottom: f64,
}

impl PageScrollGeometry {
    fn margin(self, viewport: PageViewport) -> Result<Option<f64>, EditError> {
        let top = self.scroll_top + viewport.margin_top;
        let bottom = self.scroll_bottom - viewport.margin_bottom;
        let margin = self.caret_top - top;
        if ![top, bottom, self.caret_top, self.caret_bottom, margin]
            .into_iter()
            .all(f64::is_finite)
            || self.scroll_top > self.scroll_bottom
            || self.caret_top > self.caret_bottom
        {
            return Err(EditError::InvalidRange);
        }
        Ok((self.caret_top > top && self.caret_bottom < bottom).then_some(margin))
    }
}

/// Measurements for Delete Line when line wrapping is on. Report the block
/// and caret bottoms in the same coordinate system. The block includes all
/// displayed rows and widgets on that line, not just the caret's row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeleteLineWrap {
    pub block_bottom: f64,
    pub caret_bottom: f64,
    pub default_line_height: f64,
}

impl DeleteLineWrap {
    pub(super) fn distance(self) -> Result<f64, EditError> {
        let distance = (self.block_bottom - self.caret_bottom) + self.default_line_height / 2.0;
        if !distance.is_finite()
            || !self.default_line_height.is_finite()
            || self.default_line_height < 0.0
        {
            return Err(EditError::InvalidRange);
        }
        Ok(distance)
    }
}

/// Override ordinary selection reveal after a page cursor move. Align `head`
/// at the top of the editor's own scroller plus `y_margin`. Reveal it
/// horizontally by the nearest edge with the default five-unit margin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageScrollTarget {
    pub head: usize,
    pub y_margin: f64,
}

/// Lossless page alignment effect. A host reads it from the accepted
/// transaction. The position maps through edits with before association.
pub static PAGE_SCROLL_INTO_VIEW: LazyLock<StateEffectType<PageScrollTarget>> =
    LazyLock::new(|| {
        StateEffectType::with_mapping(|target: &PageScrollTarget, changes| {
            let head = EditorSelection::cursor(target.head, None, None, None)
                .map(changes, Assoc::Before)
                .ok()?
                .head();
            Some(PageScrollTarget { head, ..*target })
        })
    });

/// Read geometry for one document snapshot in logical UTF-16 coordinates.
/// Return raw carets without skipping atomic ranges. `None` from a movement
/// or required viewport query returns a checked error, not a partial move.
pub trait VerticalGeometry {
    /// Step one displayed row when `distance` is `None`. Otherwise use the
    /// requested distance in layout units. Preserve or set the goal column,
    /// and return the original head when there is nowhere further to move.
    fn move_vertically(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
        distance: Option<f64>,
    ) -> Option<SelectionRange>;

    /// Find the boundary of the current displayed row, using the start
    /// caret's association at wrap points. Cursor line moves query this
    /// when the vertical step leaves the head unchanged.
    fn move_to_line_boundary(
        &mut self,
        _start: SelectionRange,
        _direction: Assoc,
    ) -> Option<SelectionRange> {
        None
    }

    /// Supply the editor and window sizes for a page movement.
    fn page_viewport(&mut self) -> Option<PageViewport> {
        None
    }

    /// Read the old main caret (default affinity) and the scroller bounds.
    /// `None` leaves ordinary selection reveal in place.
    fn page_scroll_geometry(&mut self, _old_main_head: usize) -> Option<PageScrollGeometry> {
        None
    }

    /// Measure the full block and the caret at `head` for Delete Line. Use
    /// `assoc` to disambiguate a caret at a wrap. Return `None` if wrapping
    /// is off or the caret cannot be measured; the move uses its usual step.
    fn delete_line_wrap(&mut self, _head: usize, _assoc: Assoc) -> Option<DeleteLineWrap> {
        None
    }
}

macro_rules! vertical_commands {
    ($($(#[$doc:meta])* $name:ident, $direction:ident, $page:literal, $extend:literal;)*) => {
        $($(#[$doc])*
        pub fn $name(
            state: &EditorState,
            geometry: &mut dyn VerticalGeometry,
        ) -> Result<Option<TransactionPlan>, EditError> {
            vertical(state, geometry, Assoc::$direction, $page, $extend, None)
        })*
    };
}

vertical_commands! {
    /// Move a caret up a displayed row or, if blocked, to its start. Collapse nonempty ranges.
    cursor_line_up, Before, false, false;
    /// Move a caret down a displayed row or, if blocked, to its end. Collapse nonempty ranges.
    cursor_line_down, After, false, false;
    /// Extend each range up a displayed row without the cursor-line boundary fallback.
    select_line_up, Before, false, true;
    /// Extend each range down a displayed row without the cursor-line boundary fallback.
    select_line_down, After, false, true;
    /// Move a caret up by a page, or collapse a nonempty range to its start.
    /// Resolve hooks for the selection before combining it with page alignment.
    /// Dispatch the returned plan as a spec so hooks also see the combined plan.
    cursor_page_up, Before, true, false;
    /// Move a caret down by a page, or collapse a nonempty range to its end.
    /// Resolve and dispatch the plan as in [`cursor_page_up`].
    cursor_page_down, After, true, false;
    /// Extend each range up by a page. Request ordinary reveal, not top alignment.
    select_page_up, Before, true, true;
    /// Extend each range down by a page. Request ordinary reveal, not top alignment.
    select_page_down, After, true, true;
}

/// Move the cursor by a page using the host's input time in milliseconds.
/// Both hook passes see that clock when hooks do not replace the annotation.
/// Dispatch the returned plan as a spec, as with [`cursor_page_up`].
pub fn cursor_page_at_time(
    state: &EditorState,
    geometry: &mut dyn VerticalGeometry,
    direction: Assoc,
    time: u64,
) -> Result<Option<TransactionPlan>, EditError> {
    vertical(state, geometry, direction, true, false, Some(time))
}

fn vertical(
    state: &EditorState,
    geometry: &mut dyn VerticalGeometry,
    direction: Assoc,
    page: bool,
    extend: bool,
    time: Option<u64>,
) -> Result<Option<TransactionPlan>, EditError> {
    let atoms = MotionAtoms::new(state)?;
    let viewport = |geometry: &mut dyn VerticalGeometry| {
        let viewport = geometry.page_viewport().ok_or(EditError::InvalidRange)?;
        let (distance, self_scroll) = viewport.distance()?;
        Ok::<_, EditError>((viewport, distance, self_scroll))
    };
    let cursor_page = if page && !extend {
        Some(viewport(geometry)?)
    } else {
        None
    };
    let target = |start: SelectionRange| {
        let distance = match cursor_page {
            Some((_, distance, _)) => Some(distance),
            None if page => Some(viewport(geometry)?.1),
            None => None,
        };
        let moved = atoms.skip(start, geometry.move_vertically(start, direction, distance))?;
        if !extend && !page && start.head() == moved.head() {
            atoms.checked(geometry.move_to_line_boundary(start, direction))
        } else {
            Ok(moved)
        }
    };
    let plan = if page {
        move_selection_with_assoc(state, direction, extend, false, target)?
    } else {
        move_selection(state, direction, extend, target)?
    };
    let Some((viewport, _, self_scroll)) = cursor_page else {
        return Ok(plan);
    };
    let Some(mut plan) = plan else {
        return Ok(None);
    };
    let alignment = if self_scroll
        && let Some(bounds) = geometry.page_scroll_geometry(state.selection().main().head())
        && let Some(y_margin) = bounds.margin(viewport)?
        && let Some(selection) = &plan.selection
    {
        Some(PAGE_SCROLL_INTO_VIEW.of(PageScrollTarget {
            head: selection.main().head(),
            y_margin,
        }))
    } else {
        None
    };

    // The pin dispatches state.update(selection), then a second spec with
    // no edits, even when it has no scroll effect. Merge those specs before
    // the caller performs the final hook resolution.
    if let Some(time) = time {
        plan.annotations
            .push(Transaction::time_annotation().of(time));
    }
    let mut resolved = state.resolve_transaction(&[plan.as_spec()])?;
    let identity = ChangeSet::of(resolved.changes.new_length(), [])?;
    resolved.effects = EffectMapping::Full(&identity).map_effects(&resolved.effects);
    if let Some(alignment) = alignment {
        let over = resolved.changes.map_sections(plan.changes.desc(), true)?;
        resolved
            .effects
            .extend(alignment.map_with(EffectMapping::Full(&over)));
    }
    Ok(Some(resolved))
}

/// Add carets above the current heads. Skip wraps within the starting hard
/// line and duplicate heads. Make the last added range primary.
pub fn add_cursor_above(
    state: &EditorState,
    geometry: &mut dyn VerticalGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    add_cursor(state, geometry, Assoc::Before)
}

/// Add carets below the current heads. Otherwise follow [`add_cursor_above`].
pub fn add_cursor_below(
    state: &EditorState,
    geometry: &mut dyn VerticalGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    add_cursor(state, geometry, Assoc::After)
}

fn add_cursor(
    state: &EditorState,
    geometry: &mut dyn VerticalGeometry,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    let atoms = MotionAtoms::new(state)?;
    let original = state.selection().ranges();
    let mut ranges = original.to_vec();
    let mut heads: HashSet<_> = original.iter().map(SelectionRange::head).collect();
    let length = state.text().len();
    for &start in original {
        let line = state
            .text()
            .line_at(start.head())
            .ok_or(EditError::InvalidSelection)?
            .range;
        if (direction == Assoc::Before && line.start == 0)
            || (direction == Assoc::After && line.end == length)
        {
            continue;
        }
        let mut cursor = start;
        let mut visited = HashSet::from([cursor.head()]);
        loop {
            let next = atoms.skip(cursor, geometry.move_vertically(cursor, direction, None))?;
            if next.head() < line.start || next.head() > line.end {
                if heads.insert(next.head()) {
                    ranges.push(next);
                }
                break;
            }
            if next.head() == cursor.head() {
                break;
            }
            if !visited.insert(next.head()) {
                return Err(EditError::InvalidSelection);
            }
            cursor = next;
        }
    }
    if ranges.len() == original.len() {
        return Ok(None);
    }
    let main = ranges.len() - 1;
    Ok(Some(plan_with_selection(
        ChangeSet::of(length, [])?,
        EditorSelection::new(ranges, main)?,
        "select",
        true,
    )))
}
