use std::ops::Range;

use crate::{Assoc, ChangeDesc, MapMode, Text, utf16};

use super::{MergeView, Side, Utf16MergeSession};

const ALIGN_EPSILON: f64 = 0.01;

/// A block spacer planned before a line or after the end of a merge document.
/// The position counts bytes with [`MergeView`] or units with [`Utf16MergeSession`].
/// A nonpositive height in a lossless plan has no layout effect. Keep the
/// spacer in the supplied list for the next comparison.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MergeSpacer {
    pub position: usize,
    pub height: f64,
    /// True for a spacer after the last line, false for one before a line.
    pub after: bool,
}

impl MergeSpacer {
    /// Map an installed spacer through one accepted edit in its pane. Supply
    /// the resulting text. Apply this after each edit, before measuring again.
    /// A before-spacer stays before an insertion at its anchor and disappears
    /// if the edit deletes the character before it. An after-spacer tracks the
    /// other side. A mapped anchor can be inside a line, but not inside a
    /// character or recorded CRLF ending. Return `None` if the anchor cannot
    /// be mapped.
    pub fn map(self, changes: &ChangeDesc, text: &Text) -> Option<Self> {
        if changes.new_length() != text.len() {
            return None;
        }
        let (assoc, mode) = self.mapping();
        let position = changes.map_pos(self.position, assoc, mode)?;
        valid_anchor(text, position).then_some(Self { position, ..self })
    }

    /// Map a lossless spacer through one accepted edit, before measuring again.
    /// Unit anchors can be inside a surrogate pair or a stored line.
    pub fn map_utf16(self, changes: &utf16::ChangeDesc) -> Option<Self> {
        let (assoc, mode) = self.mapping();
        let position = changes.map_pos(self.position, assoc, mode)?;
        Some(Self { position, ..self })
    }

    fn mapping(self) -> (Assoc, MapMode) {
        if self.after {
            (Assoc::After, MapMode::TrackAfter)
        } else {
            (Assoc::Before, MapMode::TrackBefore)
        }
    }
}

/// Host measurements for one merge pane, in one consistent layout unit.
/// The line tops and content height include the listed old spacers but do
/// not include `document_top`. Map installed spacers with [`MergeSpacer::map`]
/// or [`MergeSpacer::map_utf16`] before measuring an edited pane. List the
/// spacers in document order, before-spacers before after-spacers at a tie.
#[derive(Clone, Copy, Debug)]
pub struct MergePaneGeometry<'a> {
    pub document_top: f64,
    pub content_height: f64,
    pub viewport_start: usize,
    pub spacers: &'a [MergeSpacer],
}

impl MergeView {
    /// Align measured unchanged content and pane bottoms. The input and
    /// output array order is A, then B, regardless of display order.
    /// `line_top` measures the block at a byte position relative to the
    /// document. The planner does not measure, install, or map spacers.
    /// Return `None` for an invalid measurement or byte position. Positions
    /// cannot split a character or recorded CRLF ending. Viewport resync
    /// requires more than 1,000 UTF-16 units of unchanged text. A recorded
    /// CRLF counts as one unit; content CRLF counts as two units.
    /// A `None` inside the result means that pane can retain its old spacers.
    pub fn plan_alignment(
        &self,
        panes: [MergePaneGeometry<'_>; 2],
        line_top: impl FnMut(Side, usize) -> Option<f64>,
    ) -> Option<[Option<Vec<MergeSpacer>>; 2]> {
        let texts = [self.state(Side::A).text(), self.state(Side::B).text()];
        for (text, pane) in texts.into_iter().zip(panes) {
            if !valid_geometry(pane, |at| valid_anchor(text, at), Policy::Byte) {
                return None;
            }
        }
        align(
            panes,
            texts.map(Text::len),
            self.chunks()
                .iter()
                .map(|chunk| [chunk.range(Side::A), chunk.range(Side::B)]),
            line_top,
            |from, to| exceeds_sync_span(texts[0], from, to),
            Policy::Byte,
        )
    }
}

impl Utf16MergeSession {
    /// Plan alignment in UTF-16 units. Geometry and results are ordered A, B.
    /// Measure block tops relative to each document. A position can split a
    /// surrogate pair. Sync inside a shared span only above 1,000 units.
    /// Return `None` for invalid geometry. A `None` entry retains that pane's
    /// spacers. The host measures, maps, and installs the spacers.
    pub fn plan_alignment(
        &self,
        panes: [MergePaneGeometry<'_>; 2],
        line_top: impl FnMut(Side, usize) -> Option<f64>,
    ) -> Option<[Option<Vec<MergeSpacer>>; 2]> {
        let lens = [Side::A, Side::B].map(|side| self.state(side).text().len());
        align_utf16(lens, self.chunks(), panes, line_top)
    }
}

pub(super) fn align_utf16(
    lens: [usize; 2],
    chunks: &[super::Utf16Chunk],
    panes: [MergePaneGeometry<'_>; 2],
    line_top: impl FnMut(Side, usize) -> Option<f64>,
) -> Option<[Option<Vec<MergeSpacer>>; 2]> {
    for (len, pane) in lens.into_iter().zip(panes) {
        if !valid_geometry(pane, |at| at <= len, Policy::Utf16) {
            return None;
        }
    }
    align(
        panes,
        lens,
        chunks
            .iter()
            .map(|chunk| [chunk.range(Side::A), chunk.range(Side::B)]),
        line_top,
        |from, to| to - from > 1000,
        Policy::Utf16,
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Policy {
    Byte,
    Utf16,
}

fn align(
    panes: [MergePaneGeometry<'_>; 2],
    lens: [usize; 2],
    chunks: impl Iterator<Item = [Range<usize>; 2]>,
    mut line_top: impl FnMut(Side, usize) -> Option<f64>,
    exceeds_sync_span: impl Fn(usize, usize) -> bool,
    policy: Policy,
) -> Option<[Option<Vec<MergeSpacer>>; 2]> {
    let mut spacers: [Vec<MergeSpacer>; 2] = Default::default();
    let mut old = panes.map(|pane| pane.spacers.iter().peekable());
    let mut offset = [0.0, 0.0];
    let top_diff = panes[1].document_top - panes[0].document_top;
    if !top_diff.is_finite() {
        return None;
    }
    if top_diff.abs() > 0.5 {
        let pane = usize::from(top_diff < 0.0);
        add(&mut spacers[pane], 0, top_diff.abs(), false);
    }
    let mut starts = [0, 0];
    let view_start = panes.map(|pane| pane.viewport_start);
    for chunk in chunks.map(Some).chain(std::iter::once(None)) {
        let ends = chunk
            .as_ref()
            .map_or(lens, |chunk| [chunk[0].start, chunk[1].start]);
        let in_view =
            |side: usize| starts[side] < view_start[side] && view_start[side] < ends[side];
        let viewport_sync = in_view(0) && in_view(1) && exceeds_sync_span(starts[0], ends[0]);
        let mut anchors = [Some(starts), None];
        if viewport_sync {
            let advance = (view_start[0] - starts[0]).max(view_start[1] - starts[1]);
            let next = [starts[0] + advance, starts[1] + advance];
            if next[0] < ends[0] && next[1] < ends[1] {
                anchors[1] = Some(next);
            }
        }
        for start in anchors.into_iter().flatten() {
            if start[0] >= ends[0] {
                continue;
            }
            for i in 0..2 {
                while old[i]
                    .peek()
                    .is_some_and(|spacer| spacer.position < start[i])
                {
                    offset[i] -= old[i].next()?.height;
                }
            }
            let a = line_top(Side::A, start[0])? + offset[0];
            let b = line_top(Side::B, start[1])? + offset[1];
            let diff = a - b;
            if !diff.is_finite() {
                return None;
            }
            if diff.abs() > ALIGN_EPSILON {
                let shorter = usize::from(diff > 0.0);
                offset[shorter] += diff.abs();
                add(&mut spacers[shorter], start[shorter], diff.abs(), false);
            }
        }
        if let Some(chunk) = chunk {
            starts = chunk.map(|range| range.end);
        }
    }
    for i in 0..2 {
        for spacer in old[i].by_ref() {
            offset[i] -= spacer.height;
        }
    }
    let height_diff = (panes[0].content_height + offset[0]) - (panes[1].content_height + offset[1]);
    if !height_diff.is_finite() {
        return None;
    }
    if height_diff > ALIGN_EPSILON {
        add(&mut spacers[1], lens[1], height_diff, true);
    } else if height_diff < -ALIGN_EPSILON || policy == Policy::Utf16 && height_diff < ALIGN_EPSILON
    {
        // The pinned field keeps this entry even at zero or slightly below
        // zero. It still participates in the next spacer comparison.
        add(&mut spacers[0], lens[0], -height_diff, true);
    }
    let [a, b] = spacers;
    Some([
        (!same_spacers(panes[0].spacers, &a, policy)).then_some(a),
        (!same_spacers(panes[1].spacers, &b, policy)).then_some(b),
    ])
}

fn valid_geometry(
    pane: MergePaneGeometry<'_>,
    valid_anchor: impl Fn(usize) -> bool,
    policy: Policy,
) -> bool {
    pane.document_top.is_finite()
        && pane.content_height.is_finite()
        && pane.content_height >= 0.0
        && valid_anchor(pane.viewport_start)
        && pane
            .spacers
            .windows(2)
            .all(|pair| pair[0].position <= pair[1].position)
        && pane.spacers.iter().all(|spacer| {
            spacer.height.is_finite()
                && (spacer.height >= 0.0
                    || policy == Policy::Utf16 && spacer.after && spacer.height > -ALIGN_EPSILON)
                && valid_anchor(spacer.position)
        })
}

fn valid_anchor(text: &Text, position: usize) -> bool {
    text.is_char_boundary(position) && !text.splits_raw_crlf(position)
}

fn exceeds_sync_span(text: &Text, from: usize, to: usize) -> bool {
    const MIN_RESYNC_WIDTH: usize = 1001;
    let Some(mut cursor) = text.cursor_range(from, to) else {
        return false;
    };
    let mut remaining = MIN_RESYNC_WIDTH;
    while let Some(part) = cursor.next() {
        remaining -= if cursor.line_break() {
            1
        } else {
            part.encode_utf16().take(remaining).count()
        };
        if remaining == 0 {
            return true;
        }
    }
    false
}

fn add(spacers: &mut Vec<MergeSpacer>, position: usize, height: f64, after: bool) {
    spacers.push(MergeSpacer {
        position,
        height,
        after,
    });
}

fn same_spacers(old: &[MergeSpacer], new: &[MergeSpacer], policy: Policy) -> bool {
    old.len() == new.len()
        && old.iter().zip(new).all(|(old, new)| {
            old.position == new.position
                && (policy == Policy::Utf16 || old.after == new.after)
                && (old.height - new.height).abs() <= 1.0
        })
}
