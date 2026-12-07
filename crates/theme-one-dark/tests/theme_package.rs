use std::collections::BTreeMap;

use codemirror_language::{
    HighlightProperties, HighlightRule, HighlightSelector, HighlightStyle, TagModifier,
};
use codemirror_theme_one_dark::{
    COLOR, Color, HighlightLayer, ONE_DARK, ONE_DARK_HIGHLIGHT_STYLE, ONE_DARK_THEME, Stroke,
    TextDecoration,
};

const PACKAGE: &str = include_str!("fixtures/theme_package.tsv");

fn rows(kind: &str) -> impl Iterator<Item = std::str::Split<'static, char>> {
    PACKAGE.lines().filter_map(move |line| {
        let mut fields = line.split('\t');
        (fields.next() == Some(kind)).then_some(fields)
    })
}

fn color(css: &str) -> Color {
    let rgba = match css {
        "black" => 0xff,
        "transparent" => 0,
        _ => {
            let hex = css.strip_prefix('#').unwrap();
            let n = u32::from_str_radix(hex, 16).unwrap();
            match hex.len() {
                3 => {
                    let full: String = hex.chars().flat_map(|digit| [digit; 2]).collect();
                    u32::from_str_radix(&full, 16).unwrap() << 8 | 255
                }
                6 => n << 8 | 255,
                8 => n,
                _ => panic!("unexpected color {css}"),
            }
        }
    };
    Color::from_rgba32(rgba)
}

#[test]
fn exports_and_palette() {
    assert_eq!(
        rows("exports").next().unwrap().collect::<Vec<_>>(),
        ["color", "oneDark", "oneDarkHighlightStyle", "oneDarkTheme"]
    );
    assert_eq!(ONE_DARK.view, ONE_DARK_THEME);
    assert_eq!(ONE_DARK.highlight, HighlightLayer::OneDark);
    assert_eq!(
        rows("options").next().unwrap().next().unwrap(),
        format!(r#"{{"dark":{}}}"#, ONE_DARK_THEME.dark)
    );
    let p = COLOR;
    #[rustfmt::skip]
    let actual = [
        ("chalky", p.chalky), ("coral", p.coral), ("cyan", p.cyan), ("invalid", p.invalid),
        ("ivory", p.ivory), ("stone", p.stone), ("malibu", p.malibu), ("sage", p.sage),
        ("whiskey", p.whiskey), ("violet", p.violet), ("darkBackground", p.dark_background),
        ("highlightBackground", p.highlight_background), ("background", p.background),
        ("tooltipBackground", p.tooltip_background), ("selection", p.selection), ("cursor", p.cursor),
    ];
    assert_eq!(
        rows("color")
            .map(|mut r| (r.next().unwrap(), color(r.next().unwrap())))
            .collect::<Vec<_>>(),
        actual
    );
}

#[test]
fn all_view_selectors_and_declarations() {
    let t = ONE_DARK_THEME;
    let mut declarations: BTreeMap<_, _> = rows("view")
        .map(|mut r| ((r.next().unwrap(), r.next().unwrap()), r.next().unwrap()))
        .collect();
    assert_eq!(declarations.len(), rows("view").count());
    let mut take = |s, p| {
        declarations
            .remove(&(s, p))
            .unwrap_or_else(|| panic!("missing {s} {p}"))
    };
    let selection = "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection";
    let brackets = "&.cm-focused .cm-matchingBracket, &.cm-focused .cm-nonmatchingBracket";
    let selected = ".cm-tooltip-autocomplete > ul > li[aria-selected]";
    let before = ".cm-tooltip .cm-tooltip-arrow:before";
    let after = ".cm-tooltip .cm-tooltip-arrow:after";
    let bg = "backgroundColor";
    assert_eq!(t.cursor, t.drop_cursor);
    assert_eq!(t.matching_bracket, t.nonmatching_bracket);
    assert_eq!(t.search_match.outline, t.selected_search_match.outline);
    #[rustfmt::skip]
    let colors = [
        ("&", "color", t.editor.foreground), ("&", bg, t.editor.background),
        (".cm-content", "caretColor", t.caret), (".cm-cursor, .cm-dropCursor", "borderLeftColor", t.cursor),
        (selection, bg, t.selection), (".cm-panels", bg, t.panels.background), (".cm-panels", "color", t.panels.foreground),
        (".cm-searchMatch", bg, t.search_match.background), (".cm-searchMatch.cm-searchMatch-selected", bg, t.selected_search_match.background),
        (".cm-activeLine", bg, t.active_line), (".cm-selectionMatch", bg, t.selection_match), (brackets, bg, t.matching_bracket),
        (".cm-gutters", bg, t.gutters.background), (".cm-gutters", "color", t.gutters.foreground), (".cm-activeLineGutter", bg, t.active_line_gutter),
        (".cm-foldPlaceholder", bg, t.fold_placeholder.background), (".cm-foldPlaceholder", "color", t.fold_placeholder.foreground),
        (".cm-tooltip", bg, t.tooltip.background), (before, "borderTopColor", t.tooltip.arrow_before.top), (before, "borderBottomColor", t.tooltip.arrow_before.bottom),
        (after, "borderTopColor", t.tooltip.arrow_after.top), (after, "borderBottomColor", t.tooltip.arrow_after.bottom),
        (selected, bg, t.selected_completion.background), (selected, "color", t.selected_completion.foreground),
    ];
    for (s, p, value) in colors {
        assert_eq!(value, color(take(s, p)), "{s} {p}");
    }
    for (s, p, stroke) in [
        (
            ".cm-panels.cm-panels-top",
            "borderBottom",
            Some(t.panels.top_border),
        ),
        (
            ".cm-panels.cm-panels-bottom",
            "borderTop",
            Some(t.panels.bottom_border),
        ),
        (".cm-searchMatch", "outline", Some(t.search_match.outline)),
        (".cm-gutters", "border", t.gutters.border),
        (".cm-foldPlaceholder", "border", t.fold_placeholder.border),
        (".cm-tooltip", "border", t.tooltip.border),
    ] {
        let css = take(s, p);
        let expected = (css != "none").then(|| {
            let (width, css_color) = css.split_once("px solid ").unwrap();
            Stroke {
                width_px: width.parse().unwrap(),
                color: color(css_color),
            }
        });
        assert_eq!(stroke, expected, "{s} {p}");
    }
    assert!(declarations.is_empty(), "untested: {declarations:?}");
}

#[test]
fn complete_ordered_highlight_definition() {
    let specs: Vec<_> = rows("syntax")
        .map(|mut row| {
            let selectors = row
                .next()
                .unwrap()
                .split(',')
                .map(|s| {
                    let Some((modifier, tag)) = s.split_once('(') else {
                        return HighlightSelector::new(s);
                    };
                    let modifier = match modifier {
                        "function" => TagModifier::Function,
                        "constant" => TagModifier::Constant,
                        "standard" => TagModifier::Standard,
                        "definition" => TagModifier::Definition,
                        "special" => TagModifier::Special,
                        _ => panic!("unknown modifier {modifier}"),
                    };
                    HighlightSelector::new(tag.strip_suffix(')').unwrap()).with_modifier(modifier)
                })
                .collect::<Vec<_>>();
            let mut props = HighlightProperties::EMPTY;
            for entry in row {
                match entry.split_once('=').unwrap() {
                    ("color", css) => props.foreground = Some(color(css)),
                    ("fontWeight", "bold") => props.bold = true,
                    ("fontStyle", "italic") => props.italic = true,
                    ("textDecoration", line) => {
                        props = props.with_text_decoration_shorthand(match line {
                            "line-through" => TextDecoration::LineThrough,
                            "underline" => TextDecoration::Underline,
                            _ => panic!("unknown line {line}"),
                        })
                    }
                    _ => panic!("unknown declaration {entry}"),
                }
            }
            (selectors, props)
        })
        .collect();
    let rules: Vec<_> = specs
        .iter()
        .map(|(tags, props)| HighlightRule::new(tags, *props))
        .collect();
    assert_eq!(ONE_DARK_HIGHLIGHT_STYLE, HighlightStyle::define(&rules));
}
