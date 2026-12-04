//! Fixed-scroller anchoring from CodeMirror view 6.44.0.
//! See `docs/licenses/codemirror-view.txt` for the upstream MIT notice.

use crate::{Assoc, ChangeDesc, MapMode, Text};

use super::{ScrollBlock, scroll_anchor_block};

/// Geometry before an edit or a change to the editor's layout.
/// Use the editor's own vertical scroller, not a window or ancestor.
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
    /// Start of the measured viewport in original UTF-8 bytes.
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

pub(in crate::view) struct ScrollAnchor {
    // None anchors to the bottom of the document rather than to a block.
    position: Option<usize>,
    height: f64,
    offset: f64,
    scale_y: f64,
}

impl ScrollAnchor {
    pub(in crate::view) fn capture(
        text: &Text,
        geometry: ScrollAnchorGeometry,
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
                |pos| text.is_valid_range(pos..pos),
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

    pub(in crate::view) fn matches_offset(&self, geometry: ScrollAnchorGeometry) -> bool {
        valid_scale(geometry.scale_y)
            && (geometry.scroll_top * geometry.scale_y - self.offset).abs() <= 1.0
    }

    pub(in crate::view) fn for_measurement(mut self) -> Self {
        // The pin divides the bottom height by scale when initializing it in
        // the measure loop, unlike the anchor taken during a transaction.
        if self.position.is_none() {
            self.height /= self.scale_y;
        }
        self
    }

    pub(in crate::view) fn map(mut self, changes: &ChangeDesc) -> Option<Self> {
        if let Some(position) = self.position {
            self.position = Some(changes.map_pos(position, Assoc::Before, MapMode::Simple)?);
        }
        Some(self)
    }

    pub(in crate::view) fn plan(
        self,
        text: &Text,
        scale_y: f64,
        height_map_height: f64,
        line_top_at: impl FnOnce(usize) -> Option<f64>,
    ) -> Option<ScrollAnchorAdjustment> {
        if !valid_scale(scale_y) {
            return None;
        }
        let height = match self.position {
            Some(pos) if text.is_valid_range(pos..pos) => line_top_at(pos)?,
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
