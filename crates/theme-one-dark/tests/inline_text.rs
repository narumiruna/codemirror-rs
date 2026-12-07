use codemirror_language::HighlightTag;
use codemirror_theme_one_dark::{
    COLOR, HighlightStyle, InlineTextPaint, TextDecoration, TextDecorationColor,
    TextDecorationStyle, TextDecorationThickness, highlight_style,
};

#[test]
fn decorating_boxes_keep_their_own_colors_and_do_not_mutate_siblings() {
    let mut outer = InlineTextPaint::new(COLOR.ivory);
    outer.descend(HighlightStyle {
        foreground: Some(COLOR.coral),
        text_decoration: Some(TextDecoration::Underline),
        text_decoration_style: Some(TextDecorationStyle::Wavy),
        text_decoration_thickness: Some(TextDecorationThickness::Pixels(3)),
        ..HighlightStyle::EMPTY
    });
    let mut link = outer.clone();
    link.descend(highlight_style(&[HighlightTag::new("link")]));
    assert_eq!(link.foreground, COLOR.stone);
    assert_eq!(link.strokes.len(), 2);
    assert_eq!(
        (
            link.strokes[0].color,
            link.strokes[0].style,
            link.strokes[0].thickness
        ),
        (
            COLOR.coral,
            TextDecorationStyle::Wavy,
            TextDecorationThickness::Pixels(3)
        )
    );
    assert_eq!(
        (
            link.strokes[1].color,
            link.strokes[1].style,
            link.strokes[1].thickness
        ),
        (
            COLOR.stone,
            TextDecorationStyle::Solid,
            TextDecorationThickness::Auto
        )
    );
    let mut child = link.clone();
    child.descend(HighlightStyle::color(COLOR.sage));
    assert_eq!(child.strokes, link.strokes);
    child.descend(HighlightStyle {
        text_decoration: Some(TextDecoration::LineThrough),
        text_decoration_color: Some(TextDecorationColor::Explicit(COLOR.cursor)),
        ..HighlightStyle::EMPTY
    });
    assert_eq!(child.strokes[2].color, COLOR.cursor);
    assert_eq!(outer.strokes.len(), 1);
    assert_eq!(outer.foreground, COLOR.coral);
}
