use codemirror_language::{
    HighlightContext, HighlightLayer::Active, HighlightProperties, HighlightStyle, HighlightTheme,
    LanguageData, LanguageFacet, LanguageId, LanguageRootId, highlighting_for_context,
    highlighting_for_language,
};

const LANGUAGE: LanguageId = LanguageId::new("codemirror-language/test");
const BOLD: HighlightProperties = HighlightProperties {
    bold: true,
    ..HighlightProperties::EMPTY
};
const STYLE: HighlightStyle<'static> =
    codemirror_language::static_highlight_style!(&[]).with_all(BOLD);

#[test]
fn language_scope_matches_the_key_and_variant() {
    let variant = LANGUAGE.with_variant(1);
    let layers = [Active(STYLE.with_language_scope(variant))];

    for (language, expected) in [
        (Some(variant), BOLD),
        (Some(LANGUAGE), HighlightProperties::EMPTY),
        (None, HighlightProperties::EMPTY),
    ] {
        assert_eq!(
            highlighting_for_language(&layers, &[], language, HighlightTheme::Light),
            expected,
        );
    }
}

#[test]
fn root_and_facet_scopes_match_by_identity() {
    let root = LanguageRootId::fresh();
    let other_root = LanguageRootId::fresh();
    let facet = LanguageFacet::new(Some(LanguageData::default()));
    let other_facet = LanguageFacet::new(Some(LanguageData::default()));
    let context = |root, facet: &LanguageFacet| {
        Some(HighlightContext::new(LANGUAGE).with_root(root, Some(facet.id())))
    };

    for (style, matching, nonmatching) in [
        (
            STYLE.with_data_facet_scope(&facet),
            context(other_root, &facet.clone()),
            context(root, &other_facet),
        ),
        (
            STYLE.with_node_type_scope(root),
            context(root, &other_facet),
            context(other_root, &facet),
        ),
    ] {
        let resolve = |context| {
            highlighting_for_context(&[Active(style)], &[], context, HighlightTheme::Light)
        };
        assert_eq!(resolve(matching), BOLD);
        assert_eq!(resolve(nonmatching), HighlightProperties::EMPTY);
    }
}

#[test]
fn language_restrictions_apply_to_root_and_facet_scopes() {
    let root = LanguageRootId::fresh();
    let facet = LanguageFacet::new(None);
    let context =
        |language| Some(HighlightContext::new(language).with_root(root, Some(facet.id())));
    for style in [
        STYLE.with_language_facet_scope(LANGUAGE, &facet),
        STYLE.with_language_node_type_scope(LANGUAGE, root),
    ] {
        let resolve = |context| {
            highlighting_for_context(&[Active(style)], &[], context, HighlightTheme::Light)
        };
        assert_eq!(resolve(context(LANGUAGE)), BOLD);
        assert_eq!(
            resolve(context(LANGUAGE.with_variant(1))),
            HighlightProperties::EMPTY,
        );
    }
}
