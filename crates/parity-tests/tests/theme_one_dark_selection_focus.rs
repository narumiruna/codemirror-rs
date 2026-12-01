//! Computed paint of actual `drawSelection` overlays in pinned Chromium.

use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Precedence, Transaction,
    theme_one_dark::{
        Color, ViewColorProperty::Background, ViewColorRole, dark_appearance,
        dark_appearance_enabled, one_dark, one_dark_theme, override_view_color, selection_paint,
    },
    view::{
        EditorView,
        selection_layers::{DrawSelectionOptions, SelectionPlatform, draw_selection},
    },
};
use serde_json::Value;

#[test]
fn drawn_selection_uses_the_focused_rule_before_general_paint() {
    let doc = "one dark";
    let selection = EditorSelection::single(0, 3);
    let paint = Compartment::new();
    let draw = Compartment::new();
    let drawing = draw_selection(DrawSelectionOptions {
        cursor_blink_rate: Some(0),
        ..Default::default()
    });
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([paint.of(Extension::default()), draw.of(drawing.clone())]),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    let mut view = EditorView::new(state);
    let color = |role, rgba| override_view_color(role, Background, Color::from_rgba32(rgba));
    let general = color(ViewColorRole::Selection, 0x1268_46ff).with_precedence(Precedence::High);
    let focus = color(ViewColorRole::FocusedSelection, 0x3456_7880);
    let clear = color(ViewColorRole::FocusedSelection, 0);
    let mut mismatches = Vec::new();
    let rows = include_str!("fixtures/one_dark_selection_focus_browser.jsonl");
    assert_eq!(rows.lines().count(), 9);
    for line in rows.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let applied =
            row["applied"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| match id.as_str().unwrap() {
                    "dark" => dark_appearance(),
                    "stock" => one_dark_theme(),
                    "combined" => one_dark(),
                    "general" => general.clone(),
                    "focus" => focus.clone(),
                    "clear" => clear.clone(),
                    id => panic!("unknown paint layer: {id}"),
                });
        let drawing = if row["drawn"].as_bool().unwrap() {
            drawing.clone()
        } else {
            Extension::default()
        };
        view.update(
            Transaction::default().with_effects([
                paint.reconfigure(Extension::group(applied)),
                draw.reconfigure(drawing),
            ]),
            (),
            |_| (None, ()),
        )
        .unwrap();
        for (focused, key) in [(true, "focused"), (false, "blurred")] {
            view.set_focus(focused, ()).unwrap();
            let state = view.state();
            assert_eq!(state.text().as_str(), doc, "{name}");
            assert_eq!(state.selection(), &selection, "{name}");
            assert_eq!(dark_appearance_enabled(state), row["dark"], "{name}");
            let actual = selection_paint(state, view.focused(), SelectionPlatform::Default)
                .drawn_selection
                .map(|color| format!("{:08x}", color.rgba32()));
            let expected = row["fill"][key].as_str();
            if actual.as_deref() != expected {
                mismatches.push(format!(
                    "{name} {key}: expected {expected:?}, got {actual:?}"
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
