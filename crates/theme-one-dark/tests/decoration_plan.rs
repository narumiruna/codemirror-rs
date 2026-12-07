use codemirror_theme_one_dark::{
    Color, TextDecoration, TextDecorationStyle, TextDecorationThickness, TextStroke,
    decoration_plan::{DecorationMetrics, DecorationPlan, GlyphInk, SkipInk},
};

const METRICS: DecorationMetrics = DecorationMetrics {
    baseline: 20,
    font_size: 20.,
    ascent: 15.,
    device_pixels_per_css_pixel: 1.,
};

fn stroke(line: TextDecoration, rgba: u32, width: u16) -> TextStroke {
    TextStroke {
        line,
        color: Color::from_rgba32(rgba),
        style: TextDecorationStyle::Solid,
        thickness: TextDecorationThickness::Pixels(width),
    }
}

#[test]
fn only_ink_in_the_stroke_band_interrupts_the_line() {
    // The top row spans the full glyph. Only the two feet reach the line.
    let mask = GlyphInk {
        left: 4,
        top: 21,
        width: 6,
        alpha: vec![255, 255, 255, 255, 255, 255, 32, 0, 0, 0, 0, 255],
    };
    let underline = stroke(TextDecoration::Underline, 0x00aa55ff, 1);
    let mut plan = DecorationPlan::default();
    plan.push_solid(underline, 0..15, &METRICS, SkipInk::Auto, &[mask]);
    let segments: Vec<_> = plan.below_glyphs.iter().map(|r| r.x.clone()).collect();
    assert_eq!(segments, [0..3, 6..8, 11..15]);
    assert!(plan.below_glyphs.iter().all(|r| r.y == (22..23)));
}

#[test]
fn gaps_merge_and_clip_even_for_overhanging_neighbor_glyphs() {
    let mask = |left| GlyphInk {
        left,
        top: 22,
        width: 3,
        alpha: vec![255; 3],
    };
    let ink = [mask(18), mask(-1), mask(3), mask(30)];
    let underline = stroke(TextDecoration::Underline, 0x00aa55ff, 2);
    let mut plan = DecorationPlan::default();
    plan.push_solid(underline, 2..20, &METRICS, SkipInk::Auto, &ink);
    assert_eq!(plan.below_glyphs.len(), 1);
    assert_eq!(plan.below_glyphs[0].x, 8..16);
}

#[test]
fn no_skip_keeps_both_underlines_and_strike_is_above_glyphs() {
    let ink = [GlyphInk {
        left: 0,
        top: 0,
        width: 10,
        alpha: vec![255; 300],
    }];
    let outer = stroke(TextDecoration::Underline, 0x00aa55ff, 6);
    let inner = stroke(TextDecoration::Underline, 0x7d8799ff, 2);
    let strike = stroke(TextDecoration::LineThrough, 0xff0000ff, 2);
    let mut plan = DecorationPlan::default();
    for line in [outer, strike, inner] {
        let skip = if line == strike {
            SkipInk::Auto
        } else {
            SkipInk::None
        };
        plan.push_solid(line, 0..10, &METRICS, skip, &ink);
    }
    assert_eq!(plan.below_glyphs.len(), 2);
    for (r, (stroke, y)) in plan
        .below_glyphs
        .iter()
        .zip([(outer, 23..29), (inner, 22..24)])
    {
        assert_eq!((r.color, &r.x, &r.y), (stroke.color, &(0..10), &y));
    }
    assert_eq!(plan.above_glyphs.len(), 1);
    let r = &plan.above_glyphs[0];
    assert_eq!((r.color, &r.x, &r.y), (strike.color, &(0..10), &(14..16)));
}
