//! Address only the position consumed by a layout operation. Keep the input
//! range in Number coordinates for extension, collapse and normalization.
use super::{EditorState, Sel, SelectionRange as R, TransactionPlan, identity, selection_plan};
use crate::utf16::{
    GroupGeometry, LineBoundaryGeometry, SubwordGeometry, VerticalGeometry,
    group::{GroupStyle, category_predicate},
    line_boundary,
    motion_atoms::MotionAtoms,
    subword::Scan,
};
use codemirror_state::{
    Assoc, EditError, Transaction, TransactionCoordinates,
    utf16::{
        SelectionRange,
        numeric::{self, PreparedTransaction},
    },
};
use codemirror_view::view::{
    ScrollStrategy,
    utf16::{ATOMIC_RANGES, ScrollTarget, numeric::scroll_effect},
};
use std::collections::HashSet;

fn sign(a: Option<Assoc>) -> f64 {
    match a {
        Some(Assoc::Before) => -1.,
        Some(Assoc::After) => 1.,
        None => 0.,
    }
}
fn index(pos: f64) -> Result<usize, EditError> {
    Ok(R::cursor(pos, 0., None, None).to_checked()?.head())
}
fn length(s: &EditorState) -> Result<usize, EditError> {
    index(s.snapshot().text().length())
}
fn input(r: R, length: usize, vertical: Option<Assoc>) -> Result<SelectionRange, EditError> {
    // A host may use the range's implicit side when there is no association.
    // Preserve the full range when representable; otherwise pass its head
    // with the side a nonempty range contributes to coordsAtPos.
    let head = index(r.head())?;
    if head > length {
        return Err(EditError::InvalidSelection);
    }
    if r.from >= 0.
        && r.to >= 0.
        && let Ok(full) = r.to_checked()
    {
        return Ok(full);
    }
    let side = r.assoc().or_else(|| {
        let dir = vertical?;
        // At the document edge moveVertically returns the stored association
        // without asking for a caret rectangle.
        (!r.is_empty() && head != if dir == Assoc::After { length } else { 0 }).then_some(
            if r.head() == r.from {
                Assoc::After
            } else {
                Assoc::Before
            },
        )
    });
    R::cursor(
        r.head(),
        sign(side),
        r.bidi_level().map(f64::from),
        r.goal_column,
    )
    .to_checked()
}
fn atoms(s: &EditorState) -> Result<MotionAtoms, EditError> {
    MotionAtoms::from_sets(length(s)?, s.facet(&ATOMIC_RANGES)?)
}

fn move_ranges(
    s: &EditorState,
    dir: Assoc,
    extend: bool,
    collapse: bool,
    compare_assoc: bool,
    mut target: impl FnMut(R) -> Result<R, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    let start = s.snapshot().selection();
    let forward = dir == Assoc::After;
    let mut ranges = Vec::with_capacity(start.ranges().len());
    for r in start.ranges() {
        let mut r = r.ok_or(EditError::InvalidSelection)?;
        ranges.push(if extend {
            if r.undirectional() && (r.head() >= r.anchor()) != forward {
                r = R::new(r.head(), r.anchor());
            }
            let m = target(r)?;
            R::range(
                r.anchor(),
                m.head(),
                m.goal_column,
                m.bidi_level().filter(|&b| b != 0).map(f64::from),
                sign(m.assoc()),
            )
        } else if collapse && !r.is_empty() {
            R::cursor(if forward { r.to } else { r.from }, 0., None, None)
        } else {
            target(r)?
        });
    }
    let next = Sel::create(ranges, start.main_index())?;
    if next.equals(start, compare_assoc)? {
        Ok(None)
    } else {
        selection_plan(s, next, true).map(Some)
    }
}

pub enum Horizontal<'a> {
    Char(&'a mut dyn GroupGeometry),
    Group(&'a mut dyn GroupGeometry, bool),
    Subword(&'a mut dyn SubwordGeometry),
}

pub fn horizontal(
    s: &EditorState,
    dir: Assoc,
    extend: bool,
    mut geometry: Horizontal<'_>,
) -> Result<Option<TransactionPlan>, EditError> {
    let length = length(s)?;
    let atoms = atoms(s)?;
    move_ranges(s, dir, extend, true, !extend, |r| {
        let start = input(r, length, None)?;
        let mut steps = None;
        let hit = match &mut geometry {
            Horizontal::Char(g) => g.move_single_char(start, dir),
            Horizontal::Group(g, windows) => {
                let mut take = category_predicate(if *windows {
                    GroupStyle::Windows
                } else {
                    GroupStyle::Standard
                });
                // Upstream does not query the categorizer until it crosses a cluster.
                let mut cat = None;
                let hit = g.move_by_char(start, dir, &mut |units| {
                    cat.get_or_insert_with(|| s.char_categorizer(r.head()))
                        .as_ref()
                        .is_ok_and(|cat| take(cat.category(units)))
                });
                if let Some(result) = cat {
                    result?;
                }
                hit
            }
            Horizontal::Subword(g) => {
                let mut scan = Scan::at(s.char_categorizer(r.from)?, r.from, dir);
                let hit = g.move_by_char(start, dir, &mut |units| {
                    scan.take(units, |pos| s.snapshot().slice_doc(pos, Some(pos + 1.)))
                });
                steps = scan.word_steps();
                hit
            }
        };
        // At a document edge the walk returns its input. skipAtoms checks
        // the original lower bound, not the projected head.
        let m = if hit == Some(start) && r.from < 0. {
            r
        } else {
            atoms.skip_walk(start, hit)?.into()
        };
        if let (Some(steps), Horizontal::Subword(g)) = (steps, &mut geometry) {
            let forward = dir == Assoc::After;
            if m.from == r.from + steps as f64 * if forward { 1. } else { -1. } {
                let units = s
                    .snapshot()
                    .slice_doc(r.head().min(m.head()), Some(r.head().max(m.head())));
                if units.len() > 1
                    && units.iter().any(|&u| u >= 0x4e00)
                    && let Some(i) = g.word_boundary(&units, dir)
                {
                    let at = if forward { r.head() } else { m.head() } + i as f64;
                    if i == 0 || i >= units.len() || at > length as f64 {
                        return Err(EditError::InvalidSelection);
                    }
                    return Ok(R::cursor(at, if forward { -1. } else { 1. }, None, None));
                }
            }
        }
        Ok(m)
    })
}

pub fn boundary(
    s: &EditorState,
    dir: Assoc,
    extend: bool,
    block: bool,
    geometry: &mut dyn LineBoundaryGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    let length = length(s)?;
    move_ranges(s, dir, extend, false, !extend, |r| {
        let start = input(r, length, None)?;
        if !block {
            return line_boundary::measured_boundary(start, dir, geometry, length, |r| {
                Ok(s.snapshot().slice_doc(r.start as f64, Some(r.end as f64)))
            })
            .map(Into::into);
        }
        if extend {
            let block = line_boundary::valid_block(geometry, start.head(), length)?;
            Ok(R::cursor(
                if dir == Assoc::After {
                    block.end
                } else {
                    block.start
                } as f64,
                0.,
                None,
                None,
            ))
        } else {
            line_boundary::measured(geometry, start, dir, false, length).map(Into::into)
        }
    })
}

pub fn vertical(
    s: &EditorState,
    dir: Assoc,
    extend: bool,
    page: bool,
    g: &mut dyn VerticalGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    vertical_plan(s, dir, extend, page, None, g)
}
fn vertical_plan(
    s: &EditorState,
    dir: Assoc,
    extend: bool,
    page: bool,
    distance: Option<f64>,
    g: &mut dyn VerticalGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    let length = length(s)?;
    let atoms = atoms(s)?;
    move_ranges(s, dir, extend, true, !extend && !page, |r| {
        let start = input(r, length, Some(dir))?;
        let distance = if page && distance.is_none() {
            Some(
                g.page_viewport()
                    .ok_or(EditError::InvalidRange)?
                    .distance()?
                    .0,
            )
        } else {
            distance
        };
        let moved = atoms.skip(start, g.move_vertically(start, dir, distance))?;
        if !extend && !page && moved.head() == start.head() {
            atoms
                .checked(g.move_to_line_boundary(start, dir))
                .map(Into::into)
        } else {
            Ok(moved.into())
        }
    })
}

pub fn add_cursor(
    s: &EditorState,
    dir: Assoc,
    g: &mut dyn VerticalGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    let length = length(s)?;
    let atoms = atoms(s)?;
    let start = s.snapshot().selection();
    let mut ranges = start
        .ranges()
        .iter()
        .copied()
        .collect::<Option<Vec<_>>>()
        .ok_or(EditError::InvalidSelection)?;
    let original = ranges.len();
    for i in 0..original {
        let r = ranges[i];
        let line = s
            .snapshot()
            .text()
            .line_at(r.head())
            .map_err(numeric::Error::from)?;
        if (dir == Assoc::Before && line.from == 0.)
            || (dir == Assoc::After && line.to == length as f64)
        {
            continue;
        }
        let mut cur = input(r, length, Some(dir))?;
        let mut seen = HashSet::from([cur.head()]);
        loop {
            let next = atoms.skip(cur, g.move_vertically(cur, dir, None))?;
            let pos = next.head();
            if !(line.from..=line.to).contains(&(pos as f64)) {
                if !ranges.iter().any(|r| r.head() == pos as f64) {
                    ranges.push(next.into());
                }
                break;
            }
            if pos == cur.head() {
                break;
            }
            if !seen.insert(pos) {
                return Err(EditError::InvalidSelection);
            }
            cur = next;
        }
    }
    if ranges.len() == original {
        return Ok(None);
    }
    let main = (ranges.len() - 1) as f64;
    selection_plan(s, Sel::create(ranges, main)?, true).map(Some)
}

/// Cursor paging resolves two transaction specs; selection paging resolves one.
pub fn page<'s>(
    s: &'s EditorState,
    g: &mut dyn VerticalGeometry,
    dir: Assoc,
    time: u64,
) -> Result<Option<PreparedTransaction<'s>>, EditError> {
    let viewport = g.page_viewport().ok_or(EditError::InvalidRange)?;
    let (distance, self_scroll) = viewport.distance()?;
    let Some(mut p) = vertical_plan(s, dir, false, true, Some(distance), g)? else {
        return Ok(None);
    };
    let mut extra = identity(s.snapshot().text().length())?;
    if self_scroll {
        let head = |sel: &Sel| index(sel.main().ok_or(EditError::InvalidSelection)?.head());
        if let Some(bounds) = g.page_scroll_geometry(head(s.snapshot().selection())?)
            && let Some(margin) = bounds.margin(viewport)?
        {
            let target = p
                .selection
                .as_ref()
                .and_then(Sel::main)
                .ok_or(EditError::InvalidSelection)?
                .head();
            extra.effects.push(scroll_effect(ScrollTarget {
                y: ScrollStrategy::Start,
                y_margin: margin,
                ..ScrollTarget::new(R::cursor(target, 0., None, None))
            }));
        }
    }
    p.annotations.push(Transaction::time_annotation().of(time));
    let coords = TransactionCoordinates::Original;
    let resolved = s.prepare_transaction([(coords, p)], true)?;
    Ok(Some(s.prepare_transaction(
        [(coords, resolved.plan().clone()), (coords, extra)],
        true,
    )?))
}
