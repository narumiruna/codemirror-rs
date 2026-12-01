use std::collections::HashMap;

use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Precedence, Transaction,
    theme_one_dark::{
        Color, ViewColorProperty, ViewColorRole, dark_appearance_enabled, editor_surface_colors,
        one_dark_theme, override_view_color, view_color,
    },
};
use serde_json::Value;

fn role(key: &str) -> ViewColorRole {
    use ViewColorRole::*;
    match key {
        "editor" => Editor,
        "content" => Content,
        "cursor" => Cursor,
        "dropCursor" => DropCursor,
        "selection" => Selection,
        "focusedSelection" => FocusedSelection,
        "nativeSelection" => NativeSelection,
        "panel" => Panel,
        "topPanel" => TopPanel,
        "bottomPanel" => BottomPanel,
        "activeLine" => ActiveLine,
        "gutter" => Gutter,
        "activeLineGutter" => ActiveLineGutter,
        "foldPlaceholder" => FoldPlaceholder,
        "tooltip" => Tooltip,
        "tooltipArrowBefore" => TooltipArrowBefore,
        "tooltipArrowAfter" => TooltipArrowAfter,
        "selectedCompletion" => SelectedCompletion,
        _ => panic!("unexpected role: {key}"),
    }
}

fn property(key: &str) -> ViewColorProperty {
    use ViewColorProperty::*;
    match key {
        "color" => Foreground,
        "backgroundColor" => Background,
        "caretColor" => Caret,
        "borderLeftColor" => BorderLeft,
        "borderTopColor" => BorderTop,
        "borderBottomColor" => BorderBottom,
        _ => panic!("unexpected color property: {key}"),
    }
}

fn color(value: &Value) -> Color {
    Color::from_rgba32(u32::from_str_radix(value.as_str().unwrap(), 16).unwrap())
}

fn group(layer: &Value) -> Extension {
    Extension::group(layer.as_object().unwrap().iter().flat_map(|(key, colors)| {
        let role = role(key);
        colors
            .as_object()
            .unwrap()
            .iter()
            .map(move |(key, value)| override_view_color(role, property(key), color(value)))
    }))
}

#[test]
fn view_color_cascade_matches_one_dark_role_probes_in_chromium() {
    let mut rows = include_str!("fixtures/one_dark_view_colors_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    let baseline = rows.next().unwrap();
    let mut layers: HashMap<_, _> = setup["layers"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.as_str(), group(value)))
        .collect();
    layers.insert("theme", one_dark_theme());
    let slot = Compartment::new();
    let text = "first word\nsecond line\nthird line";
    let mut state = EditorState::with_extensions(text, slot.of(Extension::default())).unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(0, 4)))
        .unwrap();
    let selection = state.selection().clone();
    let mut retained = None;
    for row in rows {
        let ext = row["applied"].as_array().unwrap().iter().map(|label| {
            let (layer, prec) = label
                .as_str()
                .unwrap()
                .split_once(':')
                .unwrap_or((label.as_str().unwrap(), "default"));
            let prec = match prec {
                "high" => Precedence::High,
                "default" => Precedence::Default,
                "low" => Precedence::Low,
                _ => panic!("unexpected precedence: {prec}"),
            };
            layers[layer].clone().with_precedence(prec)
        });
        state
            .update(Transaction::default().with_effects([slot.reconfigure(Extension::group(ext))]))
            .unwrap();
        assert_eq!(state.text().as_str(), text);
        assert_eq!(*state.selection(), selection);
        let name = row["name"].as_str().unwrap();
        assert_eq!(
            dark_appearance_enabled(&state),
            row["dark"].as_bool().unwrap(),
            "{name}"
        );
        for (key, props) in setup["probes"].as_object().unwrap() {
            for p in props.as_array().unwrap() {
                let prop = p.as_str().unwrap();
                let actual = view_color(&state, role(key), property(prop));
                if name == "theme" {
                    assert!(
                        actual.is_some(),
                        "unmodeled stock declaration: {key}.{prop}"
                    );
                } else if name == "removal" {
                    assert_eq!(actual, None, "role survived removal: {key}.{prop}");
                }
                if let Some(effective) = actual {
                    assert_eq!(
                        effective,
                        color(&row["actual"][key][prop]),
                        "{name} {key}.{prop}"
                    );
                } else if name == "removal" {
                    assert_eq!(row["actual"][key][prop], baseline["actual"][key][prop]);
                }
            }
        }
        let editor = editor_surface_colors(&state);
        assert_eq!(
            editor.foreground,
            view_color(&state, ViewColorRole::Editor, ViewColorProperty::Foreground)
        );
        assert_eq!(
            editor.background,
            view_color(&state, ViewColorRole::Editor, ViewColorProperty::Background)
        );
        if name == "theme" {
            retained = Some(state.clone());
        }
    }
    let retained = retained.unwrap();
    assert_eq!(
        view_color(
            &retained,
            ViewColorRole::Panel,
            ViewColorProperty::Foreground
        ),
        Some(codemirror_rs::theme_one_dark::COLOR.ivory)
    );
    assert!(dark_appearance_enabled(&retained));
}
