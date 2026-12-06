//! Fixed-scroller anchoring from CodeMirror view 6.44.0.
//! See `docs/licenses/codemirror-view.txt` for the upstream MIT notice.

use crate::{Assoc, MapMode};

use super::{ScrollBlock, scroll_anchor_block};

/// Geometry before an edit or a change to the editor's layout.
/// Use the editor's own vertical scroller, not a window or ancestor.
/// Give positions in UTF-8 bytes for the byte view and in UTF-16 units for
/// the lossless view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollAnchorGeometry {
    /// The vertical scroll offset in unscaled units, from the same layout
    /// sample as the block positions.
    pub scroll_top: f64,
    /// The full scrollable height, unscaled.
    pub scroll_height: f64,
    /// The visible client height, unscaled.
    pub client_height: f64,
    /// The scale from local to measured coordinates (1 without scaling).
    pub scale_y: f64,
    /// Estimated or measured full document height, scaled, without padding.
    /// Use the height before any compression of large document coordinates.
    pub height_map_height: f64,
    /// Top padding in scaled units.
    pub padding_top: f64,
    /// Start of the measured viewport.
    pub viewport_from: usize,
    /// The viewport's first line block, with a scaled top excluding padding.
    pub first_viewport_block: ScrollBlock,
}

/// A vertical scroll correction, before host rounding or clamping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollAnchorAdjustment {
    /// Add this value to the current offset, in unscaled units.
    By(f64),
    /// Set the offset to the current maximum vertical scroll position.
    ToBottom,
}

#[derive(Debug, Default)]
pub(in crate::view) struct ScrollAnchor(Option<AnchorSample>);

impl ScrollAnchor {
    pub(in crate::view) fn capture(
        &mut self,
        pending_scroll: bool,
        geometry: ScrollAnchorGeometry,
        valid_position: impl Fn(usize) -> bool,
        line_at_height: impl FnOnce(f64) -> Option<ScrollBlock>,
    ) -> bool {
        self.0 = if pending_scroll {
            None
        } else {
            AnchorSample::capture(geometry, valid_position, line_at_height)
        };
        self.0.is_some()
    }

    pub(in crate::view) fn prepare(
        &mut self,
        pending_scroll: bool,
        geometry: ScrollAnchorGeometry,
        valid_position: impl Fn(usize) -> bool,
        line_at_height: impl FnOnce(f64) -> Option<ScrollBlock>,
    ) -> bool {
        if pending_scroll {
            self.0 = None;
        } else if !self
            .0
            .as_ref()
            .is_some_and(|sample| sample.matches_offset(geometry))
        {
            self.0 = AnchorSample::capture(geometry, valid_position, line_at_height)
                .map(AnchorSample::for_measurement);
        }
        self.0.is_some()
    }

    pub(in crate::view) fn map(
        &mut self,
        map_pos: impl FnOnce(usize, Assoc, MapMode) -> Option<usize>,
    ) {
        if let Some(sample) = &mut self.0
            && let Some(position) = sample.position
        {
            if let Some(mapped) = map_pos(position, Assoc::Before, MapMode::Simple) {
                sample.position = Some(mapped);
            } else {
                self.0 = None;
            }
        }
    }

    pub(in crate::view) fn take_adjustment(
        &mut self,
        scale_y: f64,
        height_map_height: f64,
        valid_position: impl Fn(usize) -> bool,
        line_top_at: impl FnOnce(usize) -> Option<f64>,
    ) -> Option<ScrollAnchorAdjustment> {
        self.0
            .take()?
            .plan(scale_y, height_map_height, valid_position, line_top_at)
    }
}

#[derive(Debug)]
struct AnchorSample {
    // None anchors to the bottom of the document rather than to a block.
    position: Option<usize>,
    height: f64,
    offset: f64,
    scale_y: f64,
}

impl AnchorSample {
    fn capture(
        geometry: ScrollAnchorGeometry,
        valid_position: impl Fn(usize) -> bool,
        line_at_height: impl FnOnce(f64) -> Option<ScrollBlock>,
    ) -> Option<Self> {
        let offset = geometry.scroll_top * geometry.scale_y;
        if !offset.is_finite()
            || !valid_scale(geometry.scale_y)
            || !valid_height(geometry.scroll_height)
            || !valid_height(geometry.client_height)
            || geometry.client_height == 0.0
        {
            return None;
        }
        let near_bottom =
            geometry.scroll_top > (geometry.scroll_height - geometry.client_height - 4.0).max(1.0);
        let (position, height) = if near_bottom {
            if !valid_height(geometry.height_map_height) {
                return None;
            }
            (None, geometry.height_map_height)
        } else {
            let block = scroll_anchor_block(
                offset,
                geometry.padding_top,
                geometry.viewport_from,
                geometry.first_viewport_block,
                valid_position,
                line_at_height,
            )?;
            if !valid_height(block.top) {
                return None;
            }
            (Some(block.from), block.top)
        };
        Some(Self {
            position,
            height,
            offset,
            scale_y: geometry.scale_y,
        })
    }

    fn matches_offset(&self, geometry: ScrollAnchorGeometry) -> bool {
        valid_scale(geometry.scale_y)
            && (geometry.scroll_top * geometry.scale_y - self.offset).abs() <= 1.0
    }

    fn for_measurement(mut self) -> Self {
        // The pin divides the bottom height by scale when initializing it in
        // the measure loop, unlike the anchor taken during a transaction.
        if self.position.is_none() {
            self.height /= self.scale_y;
        }
        self
    }

    fn plan(
        self,
        scale_y: f64,
        height_map_height: f64,
        valid_position: impl Fn(usize) -> bool,
        line_top_at: impl FnOnce(usize) -> Option<f64>,
    ) -> Option<ScrollAnchorAdjustment> {
        if !valid_scale(scale_y) {
            return None;
        }
        let height = match self.position {
            Some(pos) if valid_position(pos) => line_top_at(pos)?,
            None => height_map_height,
            _ => return None,
        };
        if !valid_height(height) {
            return None;
        }
        let diff = height / scale_y - self.height / self.scale_y;
        if !diff.is_finite() || diff.abs() <= 1.0 {
            return None;
        }
        Some(match self.position {
            Some(_) => ScrollAnchorAdjustment::By(diff),
            None => ScrollAnchorAdjustment::ToBottom,
        })
    }
}

fn valid_height(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn valid_scale(value: f64) -> bool {
    value.is_finite() && value > 0.0
}
