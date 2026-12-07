//! Paint the outlines of the exact faces and glyphs chosen by the shaper.
use gpui::{PathBuilder, Pixels, Point, Window, point, px, rgb};
use parley::{Layout, PositionedLayoutItem};
use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::Size,
    outline::{DrawSettings, OutlinePen},
};

struct Pen {
    path: PathBuilder,
    origin: Point<Pixels>,
}
impl Pen {
    fn p(&self, x: f32, y: f32) -> Point<Pixels> {
        self.origin + point(px(x), px(-y))
    }
}
impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.p(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.p(x, y));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.path.curve_to(self.p(x, y), self.p(a, b));
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.path
            .cubic_bezier_to(self.p(x, y), self.p(a, b), self.p(c, d));
    }
    fn close(&mut self) {
        self.path.close();
    }
}
pub(crate) fn paint(layout: &Layout<()>, origin: Point<Pixels>, window: &mut Window) {
    for line in layout.lines() {
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(g) = item else {
                continue;
            };
            let run = g.run();
            let font = run.font();
            let Ok(face) = FontRef::from_index(font.data.as_ref(), font.index) else {
                continue;
            };
            let outlines = face.outline_glyphs();
            let coords: Vec<_> = run
                .normalized_coords()
                .iter()
                .map(|v| skrifa::instance::NormalizedCoord::from_bits(v.to_bits()))
                .collect();
            for glyph in g.positioned_glyphs() {
                let Some(outline) = outlines.get(GlyphId::new(glyph.id)) else {
                    continue;
                };
                let mut pen = Pen {
                    path: PathBuilder::fill(),
                    origin: origin + point(px(glyph.x), px(glyph.y)),
                };
                let settings =
                    DrawSettings::unhinted(Size::new(run.font_size()), coords.as_slice());
                if outline.draw(settings, &mut pen).is_ok()
                    && let Ok(path) = pen.path.build()
                {
                    window.paint_path(path, rgb(0x101010));
                }
            }
        }
    }
}
