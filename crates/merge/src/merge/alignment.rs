use crate::{Assoc, ChangeDesc, MapMode, Text};

use super::{MergeView, Side};

/// A block spacer planned before a line or after the end of a merge document.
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
    /// character or CRLF. Return `None` if the anchor cannot be mapped.
    pub fn map(self, changes: &ChangeDesc, text: &Text) -> Option<Self> {
        if changes.new_length() != text.len() {
            return None;
        }
        let (assoc, mode) = if self.after {
            (Assoc::After, MapMode::TrackAfter)
        } else {
            (Assoc::Before, MapMode::TrackBefore)
        };
        let position = changes.map_pos(self.position, assoc, mode)?;
        valid_anchor(text, position).then_some(Self { position, ..self })
    }
}

/// Host measurements for one merge pane, in one consistent layout unit.
/// The line tops and content height include the listed old spacers but do
/// not include `document_top`. Map installed spacers with [`MergeSpacer::map`]
/// before measuring an edited pane. List the spacers in document order.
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
    /// cannot split a character or CRLF.
    /// A `None` inside the result means that pane can retain its old spacers.
    pub fn plan_alignment(
        &self,
        panes: [MergePaneGeometry<'_>; 2],
        mut line_top: impl FnMut(Side, usize) -> Option<f64>,
    ) -> Option<[Option<Vec<MergeSpacer>>; 2]> {
        const ANCHOR_EPSILON: f64 = 0.01;
        let texts = [self.state(Side::A).text(), self.state(Side::B).text()];
        let lens = texts.map(Text::len);
        for (text, pane) in texts.into_iter().zip(panes) {
            if !valid_geometry(text, pane) {
                return None;
            }
        }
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
        for chunk in self.chunks().iter().map(Some).chain(std::iter::once(None)) {
            let ends = chunk.map_or(lens, |chunk| {
                [chunk.range(Side::A).start, chunk.range(Side::B).start]
            });
            let in_view =
                |side: usize| starts[side] < view_start[side] && view_start[side] < ends[side];
            let viewport_sync =
                in_view(0) && in_view(1) && exceeds_sync_span(texts[0], starts[0], ends[0]);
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
                if diff.abs() > ANCHOR_EPSILON {
                    let shorter = usize::from(diff > 0.0);
                    offset[shorter] += diff.abs();
                    add(&mut spacers[shorter], start[shorter], diff.abs(), false);
                }
            }
            if let Some(chunk) = chunk {
                starts = [chunk.range(Side::A).end, chunk.range(Side::B).end];
            }
        }
        for i in 0..2 {
            for spacer in old[i].by_ref() {
                offset[i] -= spacer.height;
            }
        }
        let height_diff =
            (panes[0].content_height + offset[0]) - (panes[1].content_height + offset[1]);
        if !height_diff.is_finite() {
            return None;
        }
        // The reference creates a zero or negative bottom spacer for some
        // near-equal heights. Such a spacer has no layout effect.
        if height_diff.abs() > ANCHOR_EPSILON {
            let shorter = usize::from(height_diff > 0.0);
            add(
                &mut spacers[shorter],
                lens[shorter],
                height_diff.abs(),
                true,
            );
        }
        let [a, b] = spacers;
        Some([
            (!same_spacers(panes[0].spacers, &a)).then_some(a),
            (!same_spacers(panes[1].spacers, &b)).then_some(b),
        ])
    }
}

fn valid_geometry(text: &Text, pane: MergePaneGeometry<'_>) -> bool {
    pane.document_top.is_finite()
        && pane.content_height.is_finite()
        && pane.content_height >= 0.0
        && valid_anchor(text, pane.viewport_start)
        && pane
            .spacers
            .windows(2)
            .all(|pair| pair[0].position <= pair[1].position)
        && pane.spacers.iter().all(|spacer| {
            spacer.height.is_finite() && spacer.height >= 0.0 && valid_anchor(text, spacer.position)
        })
}

fn valid_anchor(text: &Text, position: usize) -> bool {
    text.is_char_boundary(position)
        && (position == 0
            || position == text.len()
            || !text.range_eq(position - 1..position + 1, "\r\n"))
}

fn exceeds_sync_span(text: &Text, from: usize, to: usize) -> bool {
    let Some(text) = text.slice(from..to) else {
        return false;
    };
    let mut width = 0;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        width += if ch == '\r' && chars.peek() == Some(&'\n') {
            0
        } else {
            ch.len_utf16()
        };
        if width > 1000 {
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

fn same_spacers(old: &[MergeSpacer], new: &[MergeSpacer]) -> bool {
    old.len() == new.len()
        && old.iter().zip(new).all(|(old, new)| {
            old.position == new.position
                && old.after == new.after
                && (old.height - new.height).abs() <= 1.0
        })
}
