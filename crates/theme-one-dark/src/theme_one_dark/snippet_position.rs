use codemirror_view::selection_layers::LayerRect;

use super::{Color, rgb};

const BORDER_COLOR: Color = rgb(0x888888);
const BORDER_WIDTH_PX: f64 = 1.4;
const HEIGHT_EM: f64 = 1.15;
const INLINE_MARGIN_PX: f64 = -0.7;

/// Stock inline marker for an empty snippet field. The content box has zero
/// width. Align its top with the surrounding text and draw a dotted stroke
/// on the physical left edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnippetFieldPositionStyle {
    pub border_color: Color,
    /// Declared stroke width in CSS pixels, before device-pixel rounding.
    pub border_width_px: f32,
    /// Marker height relative to the surrounding font size.
    pub height_em: f32,
    /// Margin in CSS pixels on each horizontal edge.
    pub horizontal_margin_px: f32,
    /// Bottom margin relative to the surrounding font size. The top margin is zero.
    pub bottom_margin_em: f32,
}

/// Return the stock `.cm-snippetFieldPosition` style for an empty field.
/// The marker is the same in light, dark, and One Dark appearance. Use this
/// style for an existing empty range in the active snippet session, not for
/// a text caret. Use [`snippet_field_position_layout`] for its paint box and
/// inline advance. The host supplies the range, text metrics, and drawing.
#[must_use]
pub const fn snippet_field_position_style() -> SnippetFieldPositionStyle {
    SnippetFieldPositionStyle {
        border_color: BORDER_COLOR,
        border_width_px: BORDER_WIDTH_PX as f32,
        height_em: HEIGHT_EM as f32,
        horizontal_margin_px: INLINE_MARGIN_PX as f32,
        bottom_margin_em: -0.7,
    }
}

/// Layout of one stock empty snippet marker, in the host's logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnippetFieldPositionLayout {
    /// Box for the dotted stroke. It does not include the inline margins.
    pub bounds: LayerRect,
    pub color: Color,
    /// Width to add to the inline run, including both margins. Can be negative.
    pub advance_px: f64,
}

impl SnippetFieldPositionLayout {
    /// Test the unclipped marker box, including gaps between dots. The host
    /// determines which row and marker are visible and maps a hit to a position.
    #[must_use]
    pub fn contains(&self, x: f64, y: f64) -> bool {
        let bounds = self.bounds;
        x >= bounds.left && x < bounds.right && y >= bounds.top && y < bounds.bottom
    }
}

/// Place an existing empty snippet marker at the physical left of its inline
/// margin box (`inline_left`) and align it with the measured text top (`text_top`).
/// Pass the surrounding font size in logical pixels and the number of device
/// pixels per logical pixel. The stroke width rounds down to whole device
/// pixels, with a minimum of one. The origin remains in logical coordinates.
///
/// This does not create markers or shape text. The host supplies the inline
/// origin after shaping and wrapping, and handles line height, clipping, paint,
/// and event routing. Returns `None` for nonfinite geometry or nonpositive font
/// sizes or scales.
#[must_use]
pub fn snippet_field_position_layout(
    inline_left: f64,
    text_top: f64,
    font_size_px: f64,
    device_scale: f64,
) -> Option<SnippetFieldPositionLayout> {
    if !font_size_px.is_finite()
        || !device_scale.is_finite()
        || font_size_px <= 0.0
        || device_scale <= 0.0
    {
        return None;
    }
    let width = (BORDER_WIDTH_PX * device_scale).floor().max(1.0) / device_scale;
    let left = inline_left + INLINE_MARGIN_PX;
    let right = left + width;
    let bottom = text_top + HEIGHT_EM * font_size_px;
    if !left.is_finite() || !right.is_finite() || !text_top.is_finite() || !bottom.is_finite() {
        return None;
    }
    Some(SnippetFieldPositionLayout {
        bounds: LayerRect {
            left,
            top: text_top,
            right,
            bottom,
        },
        color: BORDER_COLOR,
        advance_px: width + 2.0 * INLINE_MARGIN_PX,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_width_snaps_before_computing_inline_advance() {
        for (scale, width, advance) in [
            (1.25, 0.8, -0.6),
            (3.0, 4.0 / 3.0, -1.0 / 15.0),
            (5.0, 1.4, 0.0),
        ] {
            let marker = snippet_field_position_layout(3.25, -2.0, 20.0, scale).unwrap();
            assert!((marker.bounds.right - marker.bounds.left - width).abs() < 1e-12);
            assert!((marker.advance_px - advance).abs() < 1e-12);
            assert_eq!(marker.bounds.top, -2.0);
        }
    }

    #[test]
    fn invalid_measurements_do_not_place_a_marker() {
        for (x, y, font, scale) in [
            (f64::NAN, 0.0, 10.0, 1.0),
            (0.0, f64::INFINITY, 10.0, 1.0),
            (0.0, 0.0, 0.0, 1.0),
            (0.0, 0.0, -5.0, 1.0),
            (0.0, 0.0, 10.0, 0.0),
            (0.0, 0.0, 10.0, f64::INFINITY),
        ] {
            assert_eq!(snippet_field_position_layout(x, y, font, scale), None);
        }
    }
}
