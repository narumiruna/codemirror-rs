use codemirror_language::{
    HighlightContext, HighlightLayer, HighlightPaintRoot, HighlightProperties, HighlightSpan,
    HighlightStyle, HighlightTag, HighlightTheme, LanguageId, static_highlight_style,
};
use codemirror_theme_one_dark::{COLOR, ONE_DARK_HIGHLIGHT_STYLE, highlight_runs_in_root};

const HTML: LanguageId = LanguageId::new("html");
const JS: LanguageId = LanguageId::new("js");
const OUTER: HighlightStyle = static_highlight_style!(&[])
    .with_language_scope(HTML)
    .with_all(HighlightProperties::color(COLOR.cyan));
const INNER: HighlightStyle = static_highlight_style!(&[])
    .with_language_scope(JS)
    .with_all(HighlightProperties::color(COLOR.chalky));

#[test]
fn clipped_tag_and_plain_gaps_split_at_real_scope_boundaries() {
    let outer = Some(HighlightContext::new(HTML));
    let inner = Some(HighlightContext::new(JS));
    let layers = [OUTER, INNER, ONE_DARK_HIGHLIGHT_STYLE].map(HighlightLayer::Active);
    let mut root = HighlightPaintRoot::default();
    root.mount(&layers);
    let keyword = [HighlightTag::new("keyword")];
    let run = |root: &HighlightPaintRoot<'_>| {
        highlight_runs_in_root(
            root,
            &layers,
            HighlightTheme::Dark,
            3..18,
            [
                HighlightSpan {
                    range: 0..6,
                    tags: &keyword,
                },
                HighlightSpan {
                    range: 10..13,
                    tags: &keyword,
                },
            ],
            [
                (0..20, outer),
                (2..8, inner),
                (4..5, None),
                (10..14, inner),
                (15..16, None),
            ],
        )
        .unwrap()
        .into_iter()
        .map(|(r, s)| (r, s.foreground))
        .collect::<Vec<_>>()
    };
    let c = |v| Some(v);
    assert_eq!(
        run(&root),
        [
            (3..4, c(COLOR.chalky)),
            (4..5, c(COLOR.violet)),
            (5..8, c(COLOR.chalky)),
            (8..10, c(COLOR.cyan)),
            (10..14, c(COLOR.chalky)),
            (14..15, c(COLOR.cyan)),
            (15..16, None),
            (16..18, c(COLOR.cyan))
        ]
    );
    root.mount(&[layers[2], layers[1]]);
    assert_eq!(
        run(&root)[..2],
        [(3..6, c(COLOR.violet)), (6..8, c(COLOR.chalky))]
    );
}

#[test]
fn coincident_roots_are_ordered_but_crossing_intervals_are_not_syntax_roots() {
    let mut root = HighlightPaintRoot::default();
    let layers = [HighlightLayer::Active(OUTER)];
    root.mount(&layers);
    let outer = Some(HighlightContext::new(HTML));
    let resolve = |scopes, spans| {
        highlight_runs_in_root(&root, &layers, HighlightTheme::Light, 3..8, spans, scopes)
    };
    assert_eq!(
        resolve(vec![(0..9, outer), (0..9, None)], vec![]).unwrap(),
        [(3..8, HighlightProperties::EMPTY)]
    );
    assert!(resolve(vec![(0..6, outer), (5..10, None)], vec![]).is_none());
    assert!(
        resolve(
            vec![],
            vec![
                HighlightSpan {
                    range: 2..6,
                    tags: &[]
                },
                HighlightSpan {
                    range: 5..8,
                    tags: &[]
                }
            ]
        )
        .is_none()
    );
}
