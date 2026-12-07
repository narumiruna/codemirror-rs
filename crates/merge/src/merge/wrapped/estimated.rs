//! Wrapped gap and ancestor scroll geometry adapted from @codemirror/view
//! 6.44.0. See `docs/licenses/codemirror-view.txt` for the upstream MIT notice.

use super::{Side, WrappedMergeLayout};
use crate::{
    Assoc, MapMode,
    utf16::{ChangeDesc, Text},
};

/// Fill contiguous gaps between host measurements using the view 6.44.0
/// wrapped-gap estimate. `columns` is content width divided by glyph width,
/// not the number of characters that fit on an already wrapped visual row.
/// Keep measured heights after unmount; invalidate rows changed by edits or resize.
/// Returns successive block-top differences (including the last block to EOF).
/// Measured split blocks can supply their combined stored-line height here;
/// use `plan_alignment` when an anchor is internal to a block.
pub fn estimated_wrap_heights(
    doc: &Text,
    measured: &[Option<f64>],
    line_height: f64,
    columns: f64,
) -> Option<Vec<f64>> {
    if measured.len() != doc.line_count()
        || !line_height.is_finite()
        || line_height <= 0.
        || !columns.is_finite()
        || columns <= 0.
    {
        return None;
    }
    let columns = columns.max(5.);
    let mut heights = Vec::with_capacity(measured.len());
    while heights.len() < measured.len() {
        let i = heights.len();
        if let Some(h) = measured[i] {
            if !h.is_finite() || h < 0. {
                return None;
            }
            heights.push(h);
            continue;
        }
        let count = measured[i..].iter().take_while(|x| x.is_none()).count();
        let start = doc.line(i + 1)?.range.start;
        let length = (doc.line(i + count)?.range.end - start) as f64;
        let lines = count as f64;
        let extra = line_height * ((length - lines * columns * 0.5) / columns).ceil().max(0.);
        let total = line_height * lines + extra;
        if !total.is_finite() {
            return None;
        }
        let per_unit = if length > lines + 1. {
            extra / (length - lines - 1.)
        } else {
            0.
        };
        let mut top = 0.;
        for k in 1..count {
            let line = doc.line(i + k + 1)?.range;
            let units = line.start - start - k;
            let next = (line_height * k as f64 + per_unit * units as f64)
                .min(total - line_height - per_unit * line.len() as f64)
                .max(top);
            heights.push(next - top);
            top = next;
        }
        heights.push(total - top);
    }
    Some(heights)
}

/// Transaction-time anchor for a shared ancestor scroller. Capture from the
/// focused (or actively wheel-scrolled) pane, not once per pane. Without an
/// active pane, keep the ancestor's scroll offset. Discard on explicit scroll.
#[derive(Debug)]
pub struct WrappedMergeAnchor {
    side: Side,
    position: Option<usize>,
    block_top: f64,
    offset: f64,
}

impl WrappedMergeLayout {
    /// Capture a line anchor at offset + 12, or the bottom within four pixels.
    /// Coordinates assume no padding and no scale. `doc` is the sampled pane.
    pub fn anchor(
        &self,
        side: Side,
        doc: &Text,
        viewport_height: f64,
    ) -> Option<WrappedMergeAnchor> {
        if !viewport_height.is_finite() || viewport_height <= 0. {
            return None;
        }
        let pane = &self.panes[usize::from(side == Side::B)];
        if pane.line_tops.len() != doc.line_count() {
            return None;
        }
        let at_bottom = self.scroll_top > (self.content_height - viewport_height - 4.).max(1.);
        let i = pane
            .block_tops
            .partition_point(|&top| top < self.scroll_top + 12.)
            .saturating_sub(1)
            .min(doc.line_count() - 1);
        Some(WrappedMergeAnchor {
            side,
            position: if at_bottom {
                None
            } else {
                Some(doc.line(i + 1)?.range.start)
            },
            block_top: pane.block_tops[i],
            offset: self.scroll_top,
        })
    }
}
impl WrappedMergeAnchor {
    /// Map the anchor once per accepted step on its pane.
    pub fn map(&mut self, side: Side, changes: &ChangeDesc) -> Option<()> {
        if side == self.side
            && let Some(at) = self.position
        {
            self.position = Some(changes.map_pos(at, Assoc::Before, MapMode::Simple)?);
        }
        Some(())
    }
    /// Resolve once after layout. Do not override intervening user scroll.
    pub fn resolve(
        self,
        layout: &WrappedMergeLayout,
        doc: &Text,
        current_offset: f64,
        viewport_height: f64,
    ) -> Option<f64> {
        if !current_offset.is_finite() || !viewport_height.is_finite() || viewport_height <= 0. {
            return None;
        }
        let maximum = (layout.content_height - viewport_height).max(0.);
        if (current_offset - self.offset).abs() > 1. {
            return Some(current_offset.clamp(0., maximum));
        }
        let Some(at) = self.position else {
            return Some(maximum);
        };
        let top = *layout.panes[usize::from(self.side == Side::B)]
            .block_tops
            .get(doc.line_at(at)?.number - 1)?;
        let delta = top - self.block_top;
        Some(
            (if delta.abs() > 1. {
                current_offset + delta
            } else {
                current_offset
            })
            .clamp(0., maximum),
        )
    }
}
