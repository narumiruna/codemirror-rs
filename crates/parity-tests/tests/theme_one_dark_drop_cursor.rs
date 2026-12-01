//! Compare actual drop and drawn caret colors with the pinned Chromium replay.

use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Precedence, Transaction,
    theme_one_dark::{
        Color, ViewColorProperty::BorderLeft, ViewColorRole::DropCursor, dark_appearance,
        dark_appearance_enabled, drop_cursor_color, one_dark, one_dark_highlighting,
        one_dark_theme, override_view_color, selection_paint,
    },
    view::{
        EditorView,
        selection_layers::{
            DrawSelectionOptions, LayerRect, SelectionPlatform, draw_selection, drop_cursor,
            drop_cursor_marker, set_drop_cursor,
        },
    },
};
use serde_json::Value;

#[test]
fn drop_cursor_uses_its_own_stock_and_declared_colors() {
    let mut rows = include_str!("fixtures/one_dark_drop_cursor_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    assert_eq!(rows.clone().count(), 12);
    let doc = setup["doc"].as_str().unwrap();
    let position = |key: &str| setup[key].as_u64().unwrap().try_into().unwrap();
    let anchor = position("anchor");
    let selection = EditorSelection::single(anchor, anchor);
    let theme = Compartment::new();
    let drag = Compartment::new();
    let tracking = drop_cursor();
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([
            draw_selection(DrawSelectionOptions {
                cursor_blink_rate: Some(0),
                ..Default::default()
            }),
            theme.of(Extension::default()),
            drag.of(tracking.clone()),
        ]),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    let mut view = EditorView::new(state);
    let override_color = |hex| {
        override_view_color(
            DropCursor,
            BorderLeft,
            Color::from_rgba32(u32::from_str_radix(hex, 16).unwrap()),
        )
    };
    let host = override_color(setup["hostColor"].as_str().unwrap());
    let clear = override_color("00000000").with_precedence(Precedence::High);
    let mut mismatches = Vec::new();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let applied =
            row["applied"]
                .as_array()
                .unwrap()
                .iter()
                .map(|layer| match layer.as_str().unwrap() {
                    "dark" => dark_appearance(),
                    "highlight" => one_dark_highlighting(),
                    "stock" => one_dark_theme(),
                    "combined" => one_dark(),
                    "high" => host.clone().with_precedence(Precedence::High),
                    "low" => host.clone().with_precedence(Precedence::Low),
                    "clear" => clear.clone(),
                    layer => panic!("unknown layer: {layer}"),
                });
        let installed = if row["installed"].as_bool().unwrap() {
            tracking.clone()
        } else {
            Extension::default()
        };
        view.set_focus(row["focused"].as_bool().unwrap(), ())
            .unwrap();
        view.update(
            Transaction::default().with_effects([
                theme.reconfigure(Extension::group(applied)),
                drag.reconfigure(installed),
            ]),
            (),
            |_| (None, ()),
        )
        .unwrap();
        if let Some(event) = row["event"].as_str() {
            let pos = match event {
                "over" => Some(position("target")),
                "leave" => None,
                _ => panic!("unexpected event: {event}"),
            };
            let effect = set_drop_cursor(view.state(), pos).unwrap().unwrap();
            view.update(Transaction::default().with_effects([effect]), (), |_| {
                (None, ())
            })
            .unwrap();
        }
        let state = view.state();
        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
        assert_eq!(dark_appearance_enabled(state), row["dark"], "{name}");
        let marker = drop_cursor_marker(state, |pos| {
            assert_eq!(pos, position("target"), "{name}");
            Some(LayerRect {
                left: 12.0,
                top: 1.0,
                right: 12.0,
                bottom: 15.0,
            })
        });
        assert_eq!(marker.is_some(), row["drop"].is_string(), "{name}");
        if let Some(marker) = &marker {
            assert_eq!(marker.class, "cm-dropCursor", "{name}");
        }
        let drop = marker.map(|_| drop_cursor_color(state));
        let caret = selection_paint(state, view.focused(), SelectionPlatform::Default).drawn_cursor;
        for (key, color) in [("drop", drop), ("caret", caret)] {
            let actual = color.map(|color| format!("{:08x}", color.rgba32()));
            let expected = row[key].as_str();
            if actual.as_deref() != expected {
                mismatches.push(format!(
                    "{name} {key}: expected {expected:?}, got {actual:?}"
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
