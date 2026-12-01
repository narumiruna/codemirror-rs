//! Compare paint for the projected selection handles with the pinned browser styles.

use codemirror_rs::{
    Assoc, Compartment, EditorSelection, EditorState, Extension, Transaction,
    theme_one_dark::{
        Color, ViewColorProperty::Foreground, ViewColorRole::Editor, one_dark_theme,
        override_view_color, selection_handle_color,
    },
    view::selection_layers::{
        DrawSelectionOptions, LayerRect, SelectionGeometry, SelectionPlatform, draw_selection,
        draw_selection_markers,
    },
};
use serde_json::{Value, json};

struct Geometry;

impl SelectionGeometry for Geometry {
    fn caret_rect(&mut self, position: usize, _: Assoc) -> Option<LayerRect> {
        let x = match position {
            0 => 0.0,
            5 => 30.0,
            _ => panic!("unexpected selection boundary {position}"),
        };
        Some(LayerRect {
            left: x,
            right: x,
            top: 0.0,
            bottom: 16.0,
        })
    }

    fn selection_rects(&mut self, _: std::ops::Range<usize>) -> Vec<LayerRect> {
        panic!("the iOS main selection is not a drawn rectangle")
    }
}

fn color(value: &Value) -> Color {
    let hex = value.as_str().unwrap().strip_prefix('#').unwrap();
    Color::from_rgba32((u32::from_str_radix(hex, 16).unwrap() << 8) | 0xff)
}

fn css_rgb(color: Color) -> String {
    let [r, g, b, a] = color.rgba32().to_be_bytes();
    assert_eq!(a, 255);
    format!("rgb({r}, {g}, {b})")
}

#[test]
fn selection_handles_follow_the_editor_foreground_and_host_inheritance() {
    let mut rows = include_str!("fixtures/one_dark_selection_handle_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    assert_eq!(rows.clone().count(), 6);
    let doc = setup["doc"].as_str().unwrap();
    let offset = |key| usize::try_from(setup["selection"][key].as_u64().unwrap()).unwrap();
    let selection = EditorSelection::single(offset("anchor"), offset("head"));
    let host = color(&setup["hostColor"]);
    let theme = Compartment::new();
    let draw = Compartment::new();
    let with_handles = draw_selection(DrawSelectionOptions::default());
    let without_handles = draw_selection(DrawSelectionOptions {
        ios_selection_handles: Some(false),
        ..Default::default()
    });
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([
            theme.of(Extension::default()),
            draw.of(with_handles.clone()),
        ]),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    let mut mismatches = Vec::new();

    for row in rows {
        let name = row["name"].as_str().unwrap();
        let paint = match name {
            "light" | "theme-removed" => Extension::default(),
            "one-dark" | "handles-disabled" | "draw-removed" => one_dark_theme(),
            "editor-override" => Extension::group([
                override_view_color(Editor, Foreground, color(&setup["overrideColor"])),
                one_dark_theme(),
            ]),
            _ => panic!("unexpected row {name}"),
        };
        let drawing = match name {
            "draw-removed" => Extension::default(),
            "handles-disabled" => without_handles.clone(),
            _ => with_handles.clone(),
        };
        state
            .update(
                Transaction::default()
                    .with_effects([theme.reconfigure(paint), draw.reconfigure(drawing)]),
            )
            .unwrap();
        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
        let markers = draw_selection_markers(&state, SelectionPlatform::Ios, &mut Geometry);
        assert_eq!(markers.is_none(), name == "draw-removed", "{name}");
        let handles: Vec<_> = markers
            .into_iter()
            .flat_map(|markers| markers.selection)
            .map(|mark| {
                let side = match mark.class.as_str() {
                    "cm-selectionHandle cm-selectionHandle-start" => "start",
                    "cm-selectionHandle cm-selectionHandle-end" => "end",
                    class => panic!("unexpected marker: {class}"),
                };
                let fill = css_rgb(selection_handle_color(&state, host));
                json!([side, fill])
            })
            .collect();
        let actual = json!(handles);
        if actual != row["handles"] {
            mismatches.push(format!("{name}: expected {}, got {actual}", row["handles"]));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
