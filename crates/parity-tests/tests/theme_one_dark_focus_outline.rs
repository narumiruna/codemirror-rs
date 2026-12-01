use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Precedence, Transaction,
    theme_one_dark::{
        Color, FocusOutline, Stroke, dark_appearance, dark_appearance_enabled,
        editor_focus_outline, one_dark, one_dark_highlighting, one_dark_theme,
        override_editor_focus_outline,
    },
    view::EditorView,
};
use serde_json::{Value, json};

fn stroke(width_px: u8, color: u32) -> Stroke {
    Stroke {
        width_px,
        color: Color::from_rgba32(color),
    }
}

fn outline_value(outline: FocusOutline) -> Value {
    let (style, stroke) = match outline {
        FocusOutline::Hidden => return Value::Null,
        FocusOutline::Dotted(stroke) => ("dotted", stroke),
        FocusOutline::Solid(stroke) => ("solid", stroke),
    };
    json!([
        style,
        stroke.width_px,
        format!("{:08x}", stroke.color.rgba32())
    ])
}

#[test]
fn editor_root_focus_outline_matches_pinned_chromium() {
    let slot = Compartment::new();
    let doc = "needle\nnext";
    let selection = EditorSelection::single(6, 0);
    let mut state = EditorState::with_extensions(doc, slot.of(Extension::default())).unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    let mut view = EditorView::new(state);
    let dotted = override_editor_focus_outline(FocusOutline::Dotted(stroke(3, 0xffd3_6bff)));
    let solid = override_editor_focus_outline(FocusOutline::Solid(stroke(2, 0x9bc7_ffff)));
    let hide =
        override_editor_focus_outline(FocusOutline::Hidden).with_precedence(Precedence::Highest);

    for line in include_str!("fixtures/one_dark_focus_outline_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let focused = match row["focus"].as_str().unwrap() {
            "editor" => true,
            "find" | "outside" => false,
            other => panic!("unexpected focus target: {other}"),
        };
        let layers =
            row["layers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|layer| match layer.as_str().unwrap() {
                    "dark" => dark_appearance(),
                    "highlight" => one_dark_highlighting(),
                    "theme" => one_dark_theme(),
                    "combined" => one_dark(),
                    "dotted" => dotted.clone(),
                    "solid" => solid.clone(),
                    "lowDotted" => dotted.clone().with_precedence(Precedence::Low),
                    "highSolid" => solid.clone().with_precedence(Precedence::High),
                    "hide" => hide.clone(),
                    other => panic!("unexpected layer: {other}"),
                });
        view.set_focus(focused, ()).unwrap();
        view.update(
            Transaction::default().with_effects([slot.reconfigure(Extension::group(layers))]),
            (),
            |_| (None, ()),
        )
        .unwrap();
        let state = view.state();
        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
        assert_eq!(view.focused(), focused, "{name}");
        assert_eq!(dark_appearance_enabled(state), row["dark"], "{name}");
        assert_eq!(
            outline_value(editor_focus_outline(state, view.focused())),
            row["outline"],
            "{name}"
        );
    }
}
