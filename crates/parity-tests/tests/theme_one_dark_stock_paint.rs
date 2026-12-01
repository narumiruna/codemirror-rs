//! Computed paint from the pinned One Dark, view, language, and Markdown packages.
//! This compares the native host's paint inputs, not pixels or native focus events.

use std::sync::Arc;

use codemirror_rs::{
    Assoc, Compartment, EditorSelection, EditorState, Extension, Transaction,
    language::{
        fold::{code_folding, fold_effect, fold_placeholder},
        markdown::{markdown, markdown_snapshot},
    },
    theme_one_dark::{
        Color, Stroke, TextDecoration, dark_appearance, dark_appearance_enabled,
        editor_surface_colors, fold_placeholder_style, gutter_style, highlighting_for_native,
        one_dark, one_dark_highlighting, one_dark_theme, selection_paint,
    },
    view::{
        EditorView,
        gutters::{gutter_slots, highlight_active_line_gutter, line_numbers},
        selection_layers::{
            DrawSelectionOptions, LayerRect, SelectionGeometry, SelectionPlatform, draw_selection,
            draw_selection_markers,
        },
    },
};
use serde_json::{Value, json};

fn rows(kind: &str, count: usize) -> Vec<Value> {
    let rows: Vec<_> = include_str!("fixtures/one_dark_stock_paint_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == kind)
        .collect();
    assert_eq!(rows.len(), count, "{kind}");
    rows
}

fn rgba(color: Color) -> String {
    format!("{:08x}", color.rgba32())
}

fn surface(color: Color, background: Color, border: Option<Stroke>) -> Value {
    json!({"color": rgba(color), "background": rgba(background), "border": border.map(|stroke| {
        json!({"color": rgba(stroke.color), "width": stroke.width_px, "style": "solid"})
    })})
}

struct Geometry;

impl SelectionGeometry for Geometry {
    fn caret_rect(&mut self, position: usize, _: Assoc) -> Option<LayerRect> {
        assert_eq!(position, 3);
        Some(LayerRect {
            left: 21.0,
            top: 0.0,
            right: 21.0,
            bottom: 16.0,
        })
    }

    fn selection_rects(&mut self, range: std::ops::Range<usize>) -> Vec<LayerRect> {
        assert_eq!(range, 0..3);
        vec![LayerRect {
            left: 0.0,
            top: 0.0,
            right: 21.0,
            bottom: 16.0,
        }]
    }
}

#[test]
fn selection_and_carets_follow_focus_and_draw_selection_reconfiguration() {
    let doc = "abc xyz";
    let selection = EditorSelection::single(0, 3);
    let theme = Compartment::new();
    let draw = Compartment::new();
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([
            theme.of(Extension::default()),
            draw.of(Extension::default()),
        ]),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    let mut view = EditorView::new(state);
    for row in rows("selection", 9) {
        let name = row["name"].as_str().unwrap();
        let paint = match name {
            "selection-focused" | "selection-blurred" | "ordinary-caret" => one_dark_theme(),
            "dark-focused" | "dark-blurred" | "dark-caret" => dark_appearance(),
            "light-focused" | "light-blurred" | "light-caret" => Extension::default(),
            _ => panic!("unexpected row {name}"),
        };
        let drawn = row["drawn"].as_bool().unwrap();
        let focused = row["focused"].as_bool().unwrap();
        view.set_focus(focused, ()).unwrap();
        view.update(
            Transaction::default().with_effects([
                theme.reconfigure(paint),
                draw.reconfigure(if drawn {
                    draw_selection(DrawSelectionOptions {
                        cursor_blink_rate: Some(0),
                        ..Default::default()
                    })
                } else {
                    Extension::default()
                }),
            ]),
            (),
            |_| (None, ()),
        )
        .unwrap();
        let state = view.state();
        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
        assert_eq!(dark_appearance_enabled(state), row["dark"], "{name}");
        let markers = draw_selection_markers(state, SelectionPlatform::Default, &mut Geometry);
        assert_eq!(markers.is_some(), drawn, "{name}");
        if let Some(markers) = markers {
            assert_eq!(markers.selection[0].class, "cm-selectionBackground");
            assert_eq!(markers.cursors[0].class, "cm-cursor cm-cursor-primary");
        }
        let paint = selection_paint(state, view.focused(), SelectionPlatform::Default);
        assert_eq!(
            json!(rgba(paint.native_caret)),
            row["nativeCaret"],
            "{name}"
        );
        let transparent = Color::from_rgba32(0);
        // Chromium's computed style alone cannot distinguish suppression from no declaration.
        assert_eq!(
            paint.native_selection.is_some(),
            drawn || name == "ordinary-caret",
            "{name}"
        );
        assert_eq!(
            json!(rgba(paint.native_selection.unwrap_or(transparent))),
            row["nativeSelection"],
            "{name}"
        );
        assert_eq!(
            json!(paint.drawn_selection.map(rgba)),
            row["drawnSelection"],
            "{name}"
        );
        assert_eq!(
            json!(paint.drawn_cursor.map(rgba)),
            row["drawnCursor"],
            "{name}"
        );
    }
}

#[test]
fn folded_widget_and_gutter_paint_follow_stock_theme_installation() {
    let doc = "abc\nxyz\nabc";
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([
            slot.of(Extension::default()),
            line_numbers(Default::default()),
            highlight_active_line_gutter(),
            code_folding(),
        ]),
    )
    .unwrap();
    let range = 1..3;
    state
        .update(Transaction::default().with_effects([fold_effect().of(range.clone())]))
        .unwrap();
    for row in rows("fold-and-gutter", 4) {
        let name = row["name"].as_str().unwrap();
        let paint = match name {
            "light" | "removed" => Extension::default(),
            "dark" => dark_appearance(),
            "one-dark" => one_dark_theme(),
            _ => panic!("unexpected row {name}"),
        };
        state
            .update(Transaction::default().with_effects([slot.reconfigure(paint)]))
            .unwrap();
        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(state.selection(), &EditorSelection::single(0, 0));
        assert_eq!(dark_appearance_enabled(&state), row["dark"], "{name}");
        assert_eq!(
            json!(fold_placeholder(&state, &range).unwrap().text.as_ref()),
            row["placeholder"],
            "{name}"
        );
        let slots = gutter_slots(&state, 1..=3).unwrap();
        let [numbers] = slots.as_slice() else {
            panic!("expected one line number gutter")
        };
        assert_eq!(numbers.class, "cm-lineNumbers");
        let active: Vec<_> = numbers
            .rows
            .iter()
            .filter(|row| {
                row.markers
                    .iter()
                    .any(|marker| marker.element_class == "cm-activeLineGutter")
            })
            .collect();
        assert_eq!(active.len(), 1, "{name}");
        assert_eq!(active[0].line_number, 1);
        assert!(
            active[0]
                .markers
                .iter()
                .any(|marker| marker.content.as_deref() == Some("1"))
        );
        let gutter = gutter_style(&state, numbers.side);
        assert_eq!(
            surface(
                gutter.surface.foreground,
                gutter.surface.background,
                gutter.border_right
            ),
            row["gutter"],
            "{name}"
        );
        assert_eq!(
            surface(
                gutter.active_line.foreground,
                gutter.active_line.background,
                None
            ),
            row["active"],
            "{name}"
        );
        let fold = fold_placeholder_style(&state);
        assert_eq!(
            surface(fold.foreground, fold.background, fold.border),
            row["fold"],
            "{name}"
        );
    }
}

#[test]
fn real_markdown_matches_split_combined_and_removed_installs() {
    let doc = "# Heading\n🦀 Plain **Bold** *Italic* [Link](https://example.invalid) ***Both***";
    let theme = Compartment::new();
    let syntax = Compartment::new();
    let combined = Compartment::new();
    let empty = Extension::default();
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([
            markdown(Default::default()),
            theme.of(empty.clone()),
            syntax.of(empty.clone()),
            combined.of(empty.clone()),
        ]),
    )
    .unwrap();
    let parsed = markdown_snapshot(&state).unwrap();
    let spans = parsed.highlights(0..doc.len()).unwrap();
    assert!(!spans.is_empty());
    let transparent = Color::from_rgba32(0);
    let host_text = Color::from_rgba32(0x0000_00ff);
    for row in rows("markdown", 6) {
        let name = row["name"].as_str().unwrap();
        let [view, highlight, preset] = match name {
            "bare" | "removed" => [empty.clone(), empty.clone(), empty.clone()],
            "view-only" => [one_dark_theme(), empty.clone(), empty.clone()],
            "split" => [one_dark_theme(), one_dark_highlighting(), empty.clone()],
            "highlight-only" => [empty.clone(), one_dark_highlighting(), empty.clone()],
            "combined" => [empty.clone(), empty.clone(), one_dark()],
            _ => panic!("unexpected row {name}"),
        };
        state
            .update(Transaction::default().with_effects([
                theme.reconfigure(view),
                syntax.reconfigure(highlight),
                combined.reconfigure(preset),
            ]))
            .unwrap();
        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(state.selection(), &EditorSelection::single(0, 0));
        assert!(
            Arc::ptr_eq(&markdown_snapshot(&state).unwrap(), &parsed),
            "{name}"
        );
        assert_eq!(dark_appearance_enabled(&state), row["dark"], "{name}");
        let editor = editor_surface_colors(&state);
        let foreground = editor.foreground.unwrap_or(host_text);
        assert_eq!(json!(rgba(foreground)), row["foreground"], "{name}");
        assert_eq!(
            json!(rgba(editor.background.unwrap_or(transparent))),
            row["background"],
            "{name}"
        );
        for (token, expected) in row["tokens"].as_object().unwrap() {
            let from = doc.find(token).unwrap();
            for (offset, _) in token.char_indices() {
                let style = spans
                    .iter()
                    .find(|span| span.range.contains(&(from + offset)))
                    .map(|span| {
                        highlighting_for_native(
                            &state,
                            span.tags,
                            parsed.highlight_scope(&span.range),
                        )
                    })
                    .unwrap_or_default();
                let actual = json!({"color": rgba(style.foreground.unwrap_or(foreground)),
                "weight": if style.bold { 700 } else { 400 }, "italic": style.italic,
                "decoration": match style.text_decoration {
                    Some(TextDecoration::Underline) => "underline",
                    Some(TextDecoration::LineThrough) => "line-through",
                    None => "none",
                }});
                assert_eq!(actual, *expected, "{name}:{token} at {offset}");
            }
        }
    }
}
