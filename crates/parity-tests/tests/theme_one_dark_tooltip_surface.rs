use std::collections::HashMap;

use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Precedence, Transaction,
    theme_one_dark::{
        Color,
        ViewColorProperty::{Background, Foreground},
        ViewColorRole::{Editor, SelectedCompletion, Tooltip},
        completion_selection_colors, dark_appearance, dark_appearance_enabled,
        one_dark_highlighting, one_dark_theme, override_view_color, tooltip_surface_colors,
    },
};
use serde_json::Value;

fn color(hex: &Value) -> Color {
    Color::from_rgba32(u32::from_str_radix(hex.as_str().unwrap(), 16).unwrap())
}

#[test]
fn tooltip_surface_matches_chromium_across_appearance_and_view_reconfiguration() {
    let mut rows = include_str!("fixtures/one_dark_tooltip_surface_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    let inherited_foreground = color(&setup["host"]);
    let colors = &setup["colors"];
    let layers = HashMap::from([
        ("theme", one_dark_theme()),
        ("highlight", one_dark_highlighting()),
        ("dark", dark_appearance()),
        (
            "root",
            override_view_color(Editor, Foreground, color(&colors["root"])),
        ),
        (
            "text",
            override_view_color(Tooltip, Foreground, color(&colors["text"])),
        ),
        (
            "fill",
            override_view_color(Tooltip, Background, color(&colors["fill"])),
        ),
        (
            "clear",
            override_view_color(Tooltip, Background, color(&colors["clear"])),
        ),
        (
            "selectedFill",
            override_view_color(
                SelectedCompletion,
                Background,
                color(&colors["selectedFill"]),
            ),
        ),
        (
            "selectedText",
            override_view_color(
                SelectedCompletion,
                Foreground,
                color(&colors["selectedText"]),
            ),
        ),
    ]);
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions("ca", slot.of(Extension::default())).unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(2, 2)))
        .unwrap();
    let selection = state.selection().clone();
    for row in rows {
        let installed = row["applied"].as_array().unwrap().iter().map(|label| {
            let label = label.as_str().unwrap();
            let (name, precedence) = match label.split_once(':') {
                Some((name, "high")) => (name, Precedence::High),
                Some((name, "low")) => (name, Precedence::Low),
                None => (label, Precedence::Default),
                _ => panic!("unexpected precedence: {label}"),
            };
            layers[name].clone().with_precedence(precedence)
        });
        state
            .update(
                Transaction::default()
                    .with_effects([slot.reconfigure(Extension::group(installed))]),
            )
            .unwrap();
        let name = row["name"].as_str().unwrap();
        assert_eq!(
            dark_appearance_enabled(&state),
            row["dark"].as_bool().unwrap(),
            "{name}"
        );
        assert_eq!(state.text().as_str(), "ca", "{name}");
        assert_eq!(*state.selection(), selection, "{name}");

        let surface = tooltip_surface_colors(&state, inherited_foreground);
        for role in ["tooltip", "completion"] {
            assert_eq!(
                surface.foreground,
                color(&row[role][0]),
                "{name}: {role} foreground"
            );
            assert_eq!(
                surface.background,
                color(&row[role][1]),
                "{name}: {role} background"
            );
        }
        assert_eq!(
            surface.foreground,
            color(&row["ordinaryLabel"]),
            "{name}: unselected completion foreground"
        );
        for (disabled, key) in [(false, "selected"), (true, "disabledSelected")] {
            let style = completion_selection_colors(&state, disabled);
            assert_eq!(
                style.foreground,
                color(&row[key][0]),
                "{name}: {key} foreground"
            );
            assert_eq!(
                style.background,
                color(&row[key][1]),
                "{name}: {key} background"
            );
        }
    }
}
