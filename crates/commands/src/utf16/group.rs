use codemirror_state::{
    Assoc, CharCategory, EditError,
    utf16::{EditorState, Line, SelectionRange, Text, TransactionPlan, numeric},
};
use std::borrow::Cow;

use codemirror_view::bidi::{
    BidiSpan, Direction, UNIT_BIDI_ISOLATED_RANGES, bidi_spans_from_marks_utf16,
    line_bidi_spans_utf16, move_by_char_utf16,
};

use super::{
    cluster_motion::move_while, delete::delete_by, motion_atoms::MotionAtoms, move_selection,
};

/// Move each caret in document order past leading whitespace and the next
/// group of word or non-word clusters. Collapse nonempty ranges to the edge
/// in `direction`. Use the state's word-character rule at each moving head.
/// This command does not use visual bidi order or host atomic ranges.
pub fn cursor_group_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, false, |range| {
        move_group(state, range, direction, GroupStyle::Standard)
    })
}

/// Extend each range by a logical group. Keep the anchor unless the range
/// is undirectional and its endpoints must swap to extend in `direction`.
pub fn select_group_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, true, |range| {
        move_group(state, range, direction, GroupStyle::Standard)
    })
}

/// Move each caret forward over a group and any trailing whitespace, or
/// over just whitespace if it starts there. Collapse nonempty ranges to
/// their end. Like [`cursor_group_logical`], use document order.
pub fn cursor_group_forward_win_logical(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, Assoc::After, false, |range| {
        move_group(state, range, Assoc::After, GroupStyle::Windows)
    })
}

/// Extend each range forward using the Windows rule from
/// [`cursor_group_forward_win_logical`]. Keep the anchor unless an
/// undirectional range needs to swap its endpoints.
pub fn select_group_forward_win_logical(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, Assoc::After, true, |range| {
        move_group(state, range, Assoc::After, GroupStyle::Windows)
    })
}

/// Walk visual clusters for the current snapshot using UTF-16 unit positions.
/// The geometry supplies bidi order and caret metadata. The command looks
/// up the word rule at the starting head on the first cluster and skips
/// atomic ranges after the walk.
pub trait GroupGeometry {
    /// Pass each encountered nonempty cluster to `accept`, including the
    /// first. Use `[10]` at a stored break. Stop before a rejection and
    /// return the resulting raw caret. If no step is possible, return
    /// `start` unchanged. `None` is a missing measurement.
    fn move_by_char(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
        accept: &mut dyn FnMut(&[u16]) -> bool,
    ) -> Option<SelectionRange>;

    /// Take at most one visual step. Override to avoid looking ahead to the
    /// next cluster after the step.
    fn move_single_char(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
    ) -> Option<SelectionRange> {
        let mut first = true;
        self.move_by_char(start, direction, &mut |_| std::mem::take(&mut first))
    }
}

/// Supply native horizontal geometry for commands on this exact snapshot.
/// `direction_at` gives the base direction at each stored line start. The
/// walk uses that line's installed bidi isolation marks and UTF-16 clusters.
/// It does not use vertical or wrapped-line geometry. Commands still apply
/// atomic ranges after each walk. An invalid order or cyclic group walk
/// returns no geometry rather than publishing an invalid caret.
pub fn bidi_group_geometry<'a>(
    state: &'a EditorState,
    direction_at: impl FnMut(usize) -> Direction + 'a,
) -> impl GroupGeometry + 'a {
    bidi_subword_geometry(state, direction_at, |_, _| None)
}

/// Use the native visual cluster walk with the host's word segmenter. The
/// callback receives the exact units passed to [`super::SubwordGeometry::word_boundary`].
/// Return an interior boundary in units, or `None` for a single segment.
pub fn bidi_subword_geometry<'a>(
    state: &'a EditorState,
    mut direction_at: impl FnMut(usize) -> Direction + 'a,
    word_boundary: impl FnMut(&[u16], Assoc) -> Option<usize> + 'a,
) -> impl super::SubwordGeometry + 'a {
    BidiGeometry {
        text: Cow::Borrowed(state.text()),
        order: move |line: &Line, _: &[u16]| {
            let base = direction_at(line.range.start);
            Ok((base, line_bidi_spans_utf16(state, line.number, base)?))
        },
        word_boundary,
    }
}

/// Visual traversal of the Number host's addressable document. Read marks
/// from the original snapshot; no checked selection or synthetic state is needed.
pub fn number_bidi_geometry<'a>(
    state: &numeric::EditorState,
    mut direction_at: impl FnMut(usize) -> Direction + 'a,
    word_boundary: impl FnMut(&[u16], Assoc) -> Option<usize> + 'a,
) -> Result<impl super::SubwordGeometry + 'a, EditError> {
    let marks = state.facet(&UNIT_BIDI_ISOLATED_RANGES)?;
    Ok(BidiGeometry {
        text: Cow::Owned(state.snapshot().text().to_checked()?),
        order: move |line: &Line, units: &[u16]| {
            let base = direction_at(line.range.start);
            Ok((
                base,
                bidi_spans_from_marks_utf16(units, line.range.clone(), base, &marks)?,
            ))
        },
        word_boundary,
    })
}

type AcceptCluster<'a> = &'a mut dyn FnMut(&[u16]) -> bool;

struct BidiGeometry<'a, D, W> {
    text: Cow<'a, Text>,
    order: D,
    word_boundary: W,
}

impl<D: FnMut(&Line, &[u16]) -> Result<(Direction, Vec<BidiSpan>), EditError>, W>
    BidiGeometry<'_, D, W>
{
    fn walk(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
        accept: Option<AcceptCluster<'_>>,
    ) -> Option<SelectionRange> {
        move_by_char_utf16(
            &self.text,
            start,
            direction == Assoc::After,
            &mut self.order,
            accept,
        )
        .ok()
    }
}

impl<D, W> super::SubwordGeometry for BidiGeometry<'_, D, W>
where
    D: FnMut(&Line, &[u16]) -> Result<(Direction, Vec<BidiSpan>), EditError>,
    W: FnMut(&[u16], Assoc) -> Option<usize>,
{
    fn word_boundary(&mut self, units: &[u16], direction: Assoc) -> Option<usize> {
        (self.word_boundary)(units, direction)
    }
}

impl<D: FnMut(&Line, &[u16]) -> Result<(Direction, Vec<BidiSpan>), EditError>, W> GroupGeometry
    for BidiGeometry<'_, D, W>
{
    fn move_by_char(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
        accept: &mut dyn FnMut(&[u16]) -> bool,
    ) -> Option<SelectionRange> {
        self.walk(start, direction, Some(accept))
    }

    fn move_single_char(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
    ) -> Option<SelectionRange> {
        self.walk(start, direction, None)
    }
}

/// Move by a group in the host's visual order, or collapse each nonempty
/// range to the boundary in `direction`. Skip atomic spans after a move.
pub fn cursor_group(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn GroupGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    visual_group(state, direction, false, GroupStyle::Standard, geometry)
}

/// Extend by a group in the host's visual order. Undirectional ranges can
/// swap endpoints before extending.
pub fn select_group(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn GroupGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    visual_group(state, direction, true, GroupStyle::Standard, geometry)
}

/// Move forward by a visual group and trailing whitespace. A group that
/// starts with whitespace stops before the first non-whitespace cluster.
pub fn cursor_group_forward_win(
    state: &EditorState,
    geometry: &mut dyn GroupGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    visual_group(state, Assoc::After, false, GroupStyle::Windows, geometry)
}

/// Extend forward by a visual group using the Windows rule.
pub fn select_group_forward_win(
    state: &EditorState,
    geometry: &mut dyn GroupGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    visual_group(state, Assoc::After, true, GroupStyle::Windows, geometry)
}

/// Delete the selection or to the next Windows-style visual group start.
/// Apply motion atomic skipping first, then the normal deletion policy.
/// A visual forward step can delete toward the start of the document.
pub fn delete_group_forward_win(
    state: &EditorState,
    geometry: &mut dyn GroupGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let atoms = MotionAtoms::new(state)?;
    delete_by(state, |range| {
        let mut accept = group_predicate(state, range.head(), GroupStyle::Windows);
        let target = geometry.move_by_char(range, Assoc::After, &mut accept);
        Ok(atoms.skip(range, target)?.head())
    })
}

fn visual_group(
    state: &EditorState,
    direction: Assoc,
    extend: bool,
    style: GroupStyle,
    geometry: &mut dyn GroupGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    let atoms = MotionAtoms::new(state)?;
    move_selection(state, direction, extend, |range| {
        let mut accept = group_predicate(state, range.head(), style);
        let target = geometry.move_by_char(range, direction, &mut accept);
        atoms.skip_walk(range, target)
    })
}

#[derive(Clone, Copy)]
pub(super) enum GroupStyle {
    Standard,
    Windows,
}

pub(super) fn move_group(
    state: &EditorState,
    start: SelectionRange,
    direction: Assoc,
    style: GroupStyle,
) -> Result<SelectionRange, EditError> {
    let text = state.text();
    let forward = direction == Assoc::After;
    let doc_edge = if forward { text.len() } else { 0 };
    if start.head() == doc_edge {
        return Ok(start);
    }

    let mut accept = group_predicate(state, start.head(), style);
    move_while(text, start, direction, |cluster| Ok(accept(cluster)))
}

fn group_predicate(
    state: &EditorState,
    head: usize,
    style: GroupStyle,
) -> impl FnMut(&[u16]) -> bool {
    let mut categorizer = None;
    let mut take = category_predicate(style);
    move |cluster| {
        let next = categorizer
            .get_or_insert_with(|| state.char_categorizer(head))
            .category(cluster);
        take(next)
    }
}

pub(super) fn category_predicate(style: GroupStyle) -> impl FnMut(CharCategory) -> bool {
    let mut category = None;
    move |next| {
        let take = match (style, category) {
            (_, None) => true,
            (GroupStyle::Standard, Some(CharCategory::Space)) => true,
            (GroupStyle::Windows, _) if next == CharCategory::Space => true,
            (_, Some(current)) => next == current,
        };
        if take {
            category = Some(next);
        }
        take
    }
}
