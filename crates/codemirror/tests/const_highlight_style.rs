use codemirror_rs::language::{
    HighlightLayer, HighlightProperties, HighlightRule, HighlightSelector, HighlightStyle,
    HighlightTag, HighlightTheme, highlighting_for, static_highlight_style,
};

const STYLE: HighlightStyle<'static> = static_highlight_style!(&[HighlightRule::new(
    &[HighlightSelector::new("keyword")],
    HighlightProperties {
        bold: true,
        ..HighlightProperties::EMPTY
    },
)]);

#[test]
fn public_macro_constructs_a_constant_in_a_dependent_crate() {
    let style = highlighting_for(
        &[HighlightLayer::Active(STYLE)],
        &[HighlightTag::new("keyword")],
        None,
        HighlightTheme::Light,
    );
    assert!(style.bold);
}
