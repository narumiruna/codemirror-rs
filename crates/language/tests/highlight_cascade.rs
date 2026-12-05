use std::sync::atomic::AtomicU8;

use codemirror_language::{
    Color,
    HighlightLayer::{Active, Fallback, Resolved},
    HighlightProperties, HighlightRule, HighlightSelector, HighlightStyle, HighlightTag,
    HighlightTheme, LanguageId, highlighting_for_language, static_highlight_style,
};

const LANGUAGE: LanguageId = LanguageId::new("codemirror-language/test");
const CUSTOM: HighlightProperties = HighlightProperties::color(Color::from_rgba32(0x2468_acff));
const BASE: HighlightProperties = HighlightProperties::color(Color::from_rgba32(0x8642_acff));

#[test]
fn first_registration_sets_rank_without_removing_scope_or_appearance_constraints() {
    let scoped = HighlightStyle::define(&[])
        .with_all(CUSTOM)
        .with_language_scope(LANGUAGE)
        .with_theme(HighlightTheme::Dark);
    let layers = [Fallback(scoped), Resolved(BASE), Active(scoped)];
    for (language, theme, expected) in [
        (Some(LANGUAGE), HighlightTheme::Dark, CUSTOM),
        (Some(LANGUAGE.with_variant(1)), HighlightTheme::Dark, BASE),
        (None, HighlightTheme::Dark, BASE),
        (Some(LANGUAGE), HighlightTheme::Light, BASE),
    ] {
        assert_eq!(
            highlighting_for_language(&layers, &[], language, theme),
            expected
        );
    }

    let unscoped = HighlightStyle::define(&[]).with_all(BASE);
    let layers = [Fallback(unscoped), Active(scoped)];
    assert_eq!(
        highlighting_for_language(&layers, &[], None, HighlightTheme::Dark),
        HighlightProperties::EMPTY,
    );
    assert_eq!(
        highlighting_for_language(&layers, &[], None, HighlightTheme::Light),
        BASE
    );
}

#[test]
fn constant_styles_with_the_same_rules_keep_distinct_registration_ranks() {
    const STYLE: HighlightStyle<'static> = static_highlight_style!(&[]).with_all(CUSTOM);
    const FRESH: HighlightStyle<'static> = static_highlight_style!(&[]).with_all(CUSTOM);
    assert_eq!(STYLE, FRESH);

    for (early, expected) in [(STYLE, CUSTOM), (FRESH, BASE)] {
        let layers = [Fallback(early), Resolved(BASE), Active(STYLE)];
        assert_eq!(
            highlighting_for_language(&layers, &[], None, HighlightTheme::Light),
            expected
        );
    }
}

#[test]
fn a_static_key_cannot_make_different_rule_slices_share_paint_rank() {
    static KEY: AtomicU8 = AtomicU8::new(0);
    const RULES: &[HighlightRule<'_>] = &[HighlightRule::new(
        &[HighlightSelector::new("keyword")],
        CUSTOM,
    )];
    let tags = [HighlightTag::new("keyword")];
    let fallback = HighlightStyle::define_static(&[], &KEY).with_all(BASE);
    let active = HighlightStyle::define_static(RULES, &KEY).with_all(BASE);
    let layers = [Fallback(fallback), Active(active)];
    assert_eq!(
        highlighting_for_language(&layers, &tags, None, HighlightTheme::Light),
        CUSTOM
    );
}
