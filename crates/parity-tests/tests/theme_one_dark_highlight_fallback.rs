//! Compare the installed One Dark highlighter with pinned Chromium token paint.

use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Precedence, Transaction,
    language::{
        HighlightLayer, HighlightProperties, HighlightRule, HighlightSelector, HighlightStyle,
        HighlightTag,
    },
    theme_one_dark::{
        Color, ONE_DARK_HIGHLIGHT_STYLE, dark_appearance_enabled, highlight_layer,
        highlighting_for, one_dark, one_dark_highlighting, one_dark_theme,
    },
};
use serde_json::{Value, json};

#[test]
fn earlier_fallback_registration_changes_paint_only_when_one_dark_is_active() {
    let mut rows = include_str!("fixtures/one_dark_highlight_fallback_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    assert_eq!(rows.clone().count(), 12);
    let doc = setup["doc"].as_str().unwrap();
    let anchor = usize::try_from(setup["anchor"].as_u64().unwrap()).unwrap();
    let selection = EditorSelection::single(anchor, anchor);
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(doc, slot.of(Extension::default())).unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    const CUSTOM: HighlightStyle<'static> = HighlightStyle::define(&[HighlightRule::new(
        &[HighlightSelector::new("keyword")],
        HighlightProperties {
            foreground: Some(Color::from_rgba32(0x2468_acff)),
            italic: true,
            ..HighlightProperties::EMPTY
        },
    )]);
    let stock_fallback = highlight_layer(HighlightLayer::Fallback(ONE_DARK_HIGHLIGHT_STYLE));
    let other_fallback = highlight_layer(HighlightLayer::Fallback(CUSTOM));
    let custom = highlight_layer(HighlightLayer::Active(CUSTOM));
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
                    "otherFallback" => other_fallback.clone(),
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
