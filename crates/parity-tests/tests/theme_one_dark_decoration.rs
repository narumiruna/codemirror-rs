//! Same-span computed styles from Chrome 158.0.8127.89. `capture_browser_fixture.mjs`
//! verifies the SHA-512 pins for @codemirror/theme-one-dark 6.1.3 and its dependencies.

use codemirror_rs::{
    Compartment, EditorState, Extension, Precedence, Transaction,
    language::{
        HighlightLayer, HighlightProperties, HighlightRule, HighlightSelector, HighlightStyle,
        HighlightTag, static_highlight_style,
    },
    theme_one_dark::{
        Color, TextDecoration, TextDecorationColor, TextDecorationStyle, TextDecorationThickness,
        highlight_layer, highlighting_for, layered_highlight_style, one_dark_highlighting,
    },
};
use serde_json::{Value, json};

const EMPTY: HighlightProperties = HighlightProperties::EMPTY;
const BASE: Color = Color::from_rgba32(0x1020_30ff);
const INK: Color = Color::from_rgba32(0x1357_24ff);
const CUSTOM: HighlightProperties = HighlightProperties {
    italic: true,
    text_decoration_style: Some(TextDecorationStyle::Wavy),
    text_decoration_color: Some(TextDecorationColor::Explicit(Color::from_rgba32(
        0x2468_acff,
    ))),
    text_decoration_thickness: Some(TextDecorationThickness::Pixels(3)),
    ..EMPTY
};
const TAGS: &[HighlightSelector<'static>] = &[
    HighlightSelector::new("link"),
    HighlightSelector::new("strikethrough"),
    HighlightSelector::new("keyword"),
];

fn rgb(color: Color) -> String {
    let [r, g, b, a] = color.rgba32().to_be_bytes();
    assert_eq!(a, 255);
    format!("rgb({r}, {g}, {b})")
}

#[test]
fn stock_shorthands_follow_pinned_chromium_precedence_and_removal() {
    const CUSTOM_STYLE: HighlightStyle<'static> =
        static_highlight_style!(&[HighlightRule::new(TAGS, CUSTOM)]);
    const INK_STYLE: HighlightStyle<'static> = static_highlight_style!(&[HighlightRule::new(
        TAGS,
        HighlightProperties {
            foreground: Some(INK),
            text_decoration_thickness: Some(TextDecorationThickness::Pixels(5)),
            ..EMPTY
        },
    )]);
    let custom = highlight_layer(HighlightLayer::Active(CUSTOM_STYLE));
    let ink = highlight_layer(HighlightLayer::Active(INK_STYLE));
    let slot = Compartment::new();
    let doc = "link\nstrike\nboth\nword";
    let mut state = EditorState::with_extensions(doc, slot.of(Extension::default())).unwrap();
    for line in include_str!("fixtures/one_dark_decoration_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let layers =
            row["applied"]
                .as_array()
                .unwrap()
                .iter()
                .map(|label| match label.as_str().unwrap() {
                    "custom" => custom.clone(),
                    "customHigh" => custom.clone().with_precedence(Precedence::High),
                    "ink" => ink.clone().with_precedence(Precedence::Highest),
                    "stock" => one_dark_highlighting(),
                    other => panic!("unexpected layer {other}"),
                });
        state
            .update(
                Transaction::default().with_effects([slot.reconfigure(Extension::group(layers))]),
            )
            .unwrap();
        assert_eq!(state.text().as_str(), doc, "{name}");
        for expected in row["results"].as_array().unwrap() {
            let token = expected["token"].as_str().unwrap();
            let tag_names: &[_] = match token {
                "link" => &["link"],
                "strike" => &["strikethrough"],
                "both" => &["link", "strikethrough"],
                "word" => &["keyword"],
                other => panic!("unexpected token {other}"),
            };
            let tags: Vec<_> = tag_names
                .iter()
                .map(|&name| HighlightTag::new(name))
                .collect();
            let paint = highlighting_for(&state, &tags, None);
            if expected["line"] != "none" && expected["style"] == "solid" {
                // A shorthand's winning defaults are declarations, not unset fields.
                assert_eq!(
                    paint.text_decoration_style,
                    Some(TextDecorationStyle::Solid),
                    "{name}: {token}"
                );
                assert_eq!(
                    paint.text_decoration_color,
                    Some(TextDecorationColor::CurrentColor),
                    "{name}: {token}"
                );
                if expected["thickness"] == "auto" {
                    assert_eq!(
                        paint.text_decoration_thickness,
                        Some(TextDecorationThickness::Auto),
                        "{name}: {token}"
                    );
                }
            }
            let foreground = paint.foreground.unwrap_or(BASE);
            let actual = json!({
                "token": token,
                "line": match paint.text_decoration {
                    Some(TextDecoration::Underline) => "underline",
                    Some(TextDecoration::LineThrough) => "line-through",
                    None => "none",
                },
                "style": match paint.text_decoration_style {
                    Some(TextDecorationStyle::Wavy) => "wavy",
                    Some(TextDecorationStyle::Solid) | None => "solid",
                    other => panic!("unexpected decoration style {other:?}"),
                },
                "color": rgb(match paint.text_decoration_color {
                    Some(TextDecorationColor::Explicit(color)) => color,
                    Some(TextDecorationColor::CurrentColor) | None => foreground,
                }),
                "thickness": match paint.text_decoration_thickness {
                    Some(TextDecorationThickness::Pixels(px)) => format!("{px}px"),
                    Some(TextDecorationThickness::Auto) | None => "auto".to_owned(),
                },
                "foreground": rgb(foreground),
                "italic": paint.italic,
            });
            assert_eq!(&actual, expected, "{name}: {token}");
        }
    }
}

#[test]
fn shorthand_and_line_only_are_distinct_in_both_native_cascades() {
    use codemirror_rs::theme_one_dark::HighlightLayer::{OneDark, Resolved};
    let tags = [
        HighlightTag::new("strikethrough"),
        HighlightTag::new("keyword"),
    ];
    let stock = HighlightProperties {
        text_decoration: Some(TextDecoration::LineThrough),
        text_decoration_style: Some(TextDecorationStyle::Solid),
        text_decoration_color: Some(TextDecorationColor::CurrentColor),
        text_decoration_thickness: Some(TextDecorationThickness::Auto),
        ..EMPTY
    };
    let merged = HighlightProperties {
        text_decoration: stock.text_decoration,
        ..CUSTOM
    };
    let strike_tags = &tags[..1];
    assert_eq!(
        layered_highlight_style(strike_tags, &[OneDark, Resolved(CUSTOM)], EMPTY),
        HighlightProperties {
            italic: true,
            ..stock
        }
    );
    assert_eq!(
        layered_highlight_style(strike_tags, &[Resolved(CUSTOM), OneDark], EMPTY),
        merged
    );

    let keyword = [HighlightSelector::new("keyword")];
    let strike = [HighlightSelector::new("strikethrough")];
    let custom = HighlightRule::new(&keyword, CUSTOM);
    let line_only = HighlightRule::new(
        &strike,
        HighlightProperties {
            text_decoration: stock.text_decoration,
            ..EMPTY
        },
    );
    let shorthand = HighlightRule::new(&strike, stock);
    assert_eq!(
        HighlightStyle::define(&[custom, line_only]).resolve(&tags, None),
        merged
    );
    assert_eq!(
        HighlightStyle::define(&[custom, shorthand]).resolve(&tags, None),
        HighlightProperties {
            italic: true,
            ..stock
        }
    );
    assert_eq!(
        HighlightStyle::define(&[shorthand, custom]).resolve(&tags, None),
        merged
    );
}
