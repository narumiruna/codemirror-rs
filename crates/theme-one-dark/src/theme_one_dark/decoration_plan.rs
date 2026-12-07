//! Solid inline decorations for one horizontal shaped fragment. Coordinates
//! are in device pixels. The host supplies glyph coverage in line coordinates.
use super::{Color, TextDecoration, TextDecorationStyle, TextDecorationThickness, TextStroke};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipInk {
    Auto,
    None,
}

/// Alpha coverage from one positioned glyph, in row-major order.
pub struct GlyphInk {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub alpha: Vec<u8>,
}

impl GlyphInk {
    fn intersections(&self, band: Range<i32>, padding: i32, holes: &mut Vec<Range<i32>>) {
        if self.width == 0 {
            return;
        }
        let height = (self.alpha.len() / self.width) as i32;
        let rows = (band.start - self.top).max(0)..(band.end - self.top).min(height);
        if rows.is_empty() {
            return;
        }
        let mut start = None;
        for x in 0..=self.width {
            let ink = x < self.width
                && rows
                    .clone()
                    .any(|y| self.alpha[y as usize * self.width + x] != 0);
            let pos = self.left + x as i32;
            if ink {
                start.get_or_insert(pos);
            } else if let Some(left) = start.take() {
                holes.push(left - padding..pos + padding);
            }
        }
    }
}

pub struct DecorationMetrics {
    pub baseline: i32,
    pub font_size: f32,
    pub ascent: f32,
    pub device_pixels_per_css_pixel: f32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct StrokeRect {
    pub x: Range<i32>,
    pub y: Range<i32>,
    pub color: Color,
}

#[derive(Default)]
pub struct DecorationPlan {
    pub below_glyphs: Vec<StrokeRect>,
    pub above_glyphs: Vec<StrokeRect>,
}

impl DecorationPlan {
    /// Append one solid stroke in ancestor-to-descendant order. Clip gaps to
    /// the fragment, including ink from glyphs that overhang its boundaries.
    pub fn push_solid(
        &mut self,
        stroke: TextStroke,
        x: Range<i32>,
        metrics: &DecorationMetrics,
        skip: SkipInk,
        glyphs: &[GlyphInk],
    ) {
        assert_eq!(stroke.style, TextDecorationStyle::Solid);
        let auto = (metrics.font_size / 10.).round().max(1.) as i32;
        let thickness = match stroke.thickness {
            TextDecorationThickness::Auto => auto,
            TextDecorationThickness::Pixels(n) => {
                (f32::from(n) * metrics.device_pixels_per_css_pixel).round() as i32
            }
        };
        if thickness == 0 || x.is_empty() {
            return;
        }
        let (layer, offset) = match stroke.line {
            TextDecoration::Underline => (&mut self.below_glyphs, auto.max(thickness / 2)),
            TextDecoration::LineThrough => (
                &mut self.above_glyphs,
                // Center the strike one third of the ascent above the baseline.
                -(metrics.ascent / 3. + thickness as f32 / 2.).round() as i32,
            ),
        };
        let top = metrics.baseline + offset;
        let y = top..top + thickness;
        let mut holes = Vec::new();
        if stroke.line == TextDecoration::Underline && skip == SkipInk::Auto {
            for glyph in glyphs {
                glyph.intersections(y.clone(), thickness, &mut holes);
            }
            holes.sort_unstable_by_key(|hole| hole.start);
        }
        let mut left = x.start;
        let mut emit = |from, to| {
            if from < to {
                layer.push(StrokeRect {
                    x: from..to,
                    y: y.clone(),
                    color: stroke.color,
                });
            }
        };
        for hole in holes {
            emit(left, hole.start.min(x.end));
            left = left.max(hole.end);
            if left >= x.end {
                break;
            }
        }
        emit(left, x.end);
    }
}
