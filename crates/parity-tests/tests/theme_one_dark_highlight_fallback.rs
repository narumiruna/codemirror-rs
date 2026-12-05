//! Compare the installed One Dark highlighter with pinned Chromium token paint.

use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Precedence, Transaction,
    language::{
        HighlightLayer, HighlightProperties, HighlightRule, HighlightSelector, HighlightStyle,
        HighlightTag, HighlightTheme, TagModifier,
    },
    theme_one_dark::{
        Color, ONE_DARK_HIGHLIGHT_STYLE, TextDecoration, dark_appearance_enabled, highlight_layer,
        highlighting_for, one_dark, one_dark_highlighting, one_dark_theme,
    },
};
use serde_json::{Value, json};

const CUSTOM_COLOR: Color = Color::from_rgba32(0x2468_acff);
static CUSTOM_RULES: [HighlightRule<'static>; 1] = [HighlightRule::new(
    &[HighlightSelector::new("keyword")],
    HighlightProperties {
        foreground: Some(CUSTOM_COLOR),
        italic: true,
        ..HighlightProperties::EMPTY
    },
)];

fn fresh_one_dark_style() -> HighlightStyle<'static> {
    let stock: Value =
        serde_json::from_str(include_str!("fixtures/theme_one_dark_chromium.json")).unwrap();
    let mut rules = Vec::new();
    for rule in stock["highlightRules"].as_array().unwrap() {
        let tags = rule["tags"].as_array().unwrap();
        let mut selectors: Vec<_> = tags
            .iter()
            .map(|tag| {
                let tag = tag.as_str().unwrap();
                let Some((modifier, name)) = tag.split_once('(') else {
                    return HighlightSelector::new(tag.to_owned().leak());
                };
                let name = name.strip_suffix(')').unwrap();
                HighlightSelector::new(name.to_owned().leak()).with_modifier(match modifier {
                    "constant" => TagModifier::Constant,
                    "definition" => TagModifier::Definition,
                    "function" => TagModifier::Function,
                    "special" => TagModifier::Special,
                    "standard" => TagModifier::Standard,
                    _ => panic!("unexpected modifier: {modifier}"),
                })
            })
            .collect();
        // Match the native selector order so this tests identity, not value inequality.
        if matches!(
            tags[0].as_str(),
            Some("function(variableName)" | "definition(name)")
        ) {
            selectors.swap(0, 1);
        }
        let style = &rule["style"];
        let mut properties = HighlightProperties {
            foreground: style["color"]
                .as_str()
                .map(|value| Color::from_rgba32(u32::from_str_radix(value, 16).unwrap())),
            bold: style["fontWeight"] == "700",
            italic: style["fontStyle"] == "italic",
            ..HighlightProperties::EMPTY
        };
        if let Some(line) = style["textDecorationLine"].as_str() {
            properties = properties.with_text_decoration_shorthand(match line {
                "line-through" => TextDecoration::LineThrough,
                "underline" => TextDecoration::Underline,
                _ => panic!("unexpected decoration: {line}"),
            });
        }
        rules.push(HighlightRule::new(selectors.leak(), properties));
    }
    let fresh = HighlightStyle::define(rules.leak());
    assert_eq!(fresh, ONE_DARK_HIGHLIGHT_STYLE);
    fresh
}

#[test]
fn earlier_fallback_registration_changes_paint_without_activating_a_style() {
    let mut rows = include_str!("fixtures/one_dark_highlight_fallback_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    assert_eq!(rows.clone().count(), 21);
    let doc = setup["doc"].as_str().unwrap();
    let anchor = usize::try_from(setup["anchor"].as_u64().unwrap()).unwrap();
    let selection = EditorSelection::single(anchor, anchor);
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(doc, slot.of(Extension::default())).unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    let stock_fallback = highlight_layer(HighlightLayer::Fallback(ONE_DARK_HIGHLIGHT_STYLE));
    let fresh = fresh_one_dark_style();
    let fresh_active = highlight_layer(HighlightLayer::Active(fresh));
    let fresh_fallback = highlight_layer(HighlightLayer::Fallback(fresh));
    let define_custom = || HighlightStyle::define(&CUSTOM_RULES);
    let custom_style = define_custom();
    let fresh_custom_style = define_custom();
    assert_eq!(custom_style, fresh_custom_style);
    let other_fallback = highlight_layer(HighlightLayer::Fallback(custom_style));
    let fresh_custom_fallback = highlight_layer(HighlightLayer::Fallback(fresh_custom_style));
    let custom = highlight_layer(HighlightLayer::Active(custom_style));
    let mut mismatches = Vec::new();

    for row in rows {
        let name = row["name"].as_str().unwrap();
        let layers =
            row["applied"]
                .as_array()
                .unwrap()
                .iter()
                .map(|label| match label.as_str().unwrap() {
                    "theme" => one_dark_theme(),
                    "combined" => one_dark(),
                    "highlight" => one_dark_highlighting(),
                    "fallback" => stock_fallback.clone(),
                    "fallback:high" => stock_fallback.clone().with_precedence(Precedence::High),
                    "freshActive" => fresh_active.clone(),
                    "freshFallback" => fresh_fallback.clone(),
                    "otherFallback" => other_fallback.clone(),
                    "freshCustomFallback" => fresh_custom_fallback.clone(),
                    "custom" => custom.clone(),
                    label => panic!("unexpected layer: {label}"),
                });
        state
            .update(
                Transaction::default().with_effects([slot.reconfigure(Extension::group(layers))]),
            )
            .unwrap();
        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
        assert_eq!(dark_appearance_enabled(&state), row["dark"], "{name}");
        for (token, tag) in [("keyword", "keyword"), ("comment", "lineComment")] {
            let style = highlighting_for(&state, &[HighlightTag::new(tag)], None);
            let color = style
                .foreground
                .map(|color| format!("{:08x}", color.rgba32()));
            let actual = json!({"color": color, "italic": style.italic});
            if actual != row[token] {
                mismatches.push(format!(
                    "{name}: {token}: expected {}, got {actual}",
                    row[token]
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn different_configuration_does_not_share_the_stock_registration_rank() {
    let stock = ONE_DARK_HIGHLIGHT_STYLE;
    let custom = HighlightStyle::define(&CUSTOM_RULES);
    let light_only = stock.with_theme(HighlightTheme::Light);
    for (fallback, active) in [(stock, light_only), (light_only, stock)] {
        let state = EditorState::with_extensions(
            "",
            Extension::group([
                highlight_layer(HighlightLayer::Fallback(fallback)),
                highlight_layer(HighlightLayer::Active(custom)),
                highlight_layer(HighlightLayer::Active(active)),
            ]),
        )
        .unwrap();
        let paint = highlighting_for(&state, &[HighlightTag::new("keyword")], None);
        assert_eq!(paint.foreground, Some(CUSTOM_COLOR));
        assert!(paint.italic);
    }
}
