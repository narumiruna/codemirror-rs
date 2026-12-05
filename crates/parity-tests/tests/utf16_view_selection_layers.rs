use std::ops::Range;

use codemirror_rs::{
    Assoc, ConfigurationError, EditError,
    utf16::{
        ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence,
        SelectionRange, StateConfig, Text, TextInput, TransactionChanges, TransactionSpec,
        view::{
            EditorView,
            selection_layers::{
                DrawSelectionOptions, LayerConfig, LayerRect, RectangleMarker, SelectionGeometry,
                SelectionPlatform, draw_selection, draw_selection_markers,
                get_draw_selection_config, layer, layer_metadata, rectangle_markers_for_range,
            },
        },
    },
};
use serde_json::{Value, json};

struct Geometry;

impl SelectionGeometry for Geometry {
    fn caret_rect(&mut self, position: usize, assoc: Assoc) -> Option<LayerRect> {
        let side = if assoc == Assoc::Before { -1.0 } else { 1.0 };
        let left = 10.0 * position as f64 + side;
        (position != 7).then_some(LayerRect {
            left,
            top: 2.0,
            right: left,
            bottom: 10.0,
        })
    }

    fn selection_rects(&mut self, range: Range<usize>) -> Vec<LayerRect> {
        vec![LayerRect {
            left: 10.0 * range.start as f64,
            right: 10.0 * range.end as f64,
            top: 2.0,
            bottom: 10.0,
        }]
    }
}

fn inspect(state: &EditorState) -> Value {
    fn boxes(markers: &[RectangleMarker]) -> Vec<Value> {
        markers
            .iter()
            .map(|m| {
                json!([
                    m.class,
                    m.left as i64,
                    m.top as i64,
                    m.width.map(|w| w as i64),
                    m.height as i64,
                ])
            })
            .collect()
    }
    let config = get_draw_selection_config(state);
    let mut layers = layer_metadata(state)
        .into_iter()
        .map(|layer| (layer.config.class.unwrap(), layer.z_index))
        .collect::<Vec<_>>();
    layers.sort_unstable();
    let result =
        draw_selection_markers(state, SelectionPlatform::Ios, &mut Geometry).unwrap_or_default();
    let ranges = state
        .selection()
        .ranges()
        .iter()
        .map(|range| {
            let assoc = match range.assoc() {
                Some(Assoc::After) => 1,
                Some(Assoc::Before) => -1,
                None => 0,
            };
            (range.anchor(), range.head(), assoc)
        })
        .collect::<Vec<_>>();
    json!({
        "config": {
            "cursorBlinkRate": config.cursor_blink_rate,
            "drawRangeCursor": config.draw_range_cursor,
            "iosSelectionHandles": config.ios_selection_handles,
        },
        "layers": layers,
        "cursors": boxes(&result.cursors),
        "selection": boxes(&result.selection),
        "lines": state.text().to_lines(),
        "ranges": ranges,
        "main": state.selection().main_index(),
    })
}

#[test]
fn lossless_drawing_matches_pinned_markers_and_layer_order() {
    let slot = Compartment::new();
    let custom = layer(LayerConfig {
        class: Some("custom".into()),
        above: true,
        ..Default::default()
    });
    let base = draw_selection(DrawSelectionOptions {
        cursor_blink_rate: Some(900),
        draw_range_cursor: Some(false),
        ..Default::default()
    });
    let overlay = draw_selection(DrawSelectionOptions {
        cursor_blink_rate: Some(100),
        draw_range_cursor: Some(true),
        ..Default::default()
    });
    let native = draw_selection(DrawSelectionOptions {
        cursor_blink_rate: Some(0),
        ios_selection_handles: Some(false),
        ..Default::default()
    });
    let doc = Text::from_json(r#"["a\ud83d\ude00b\r\n","\ud800x","\udc00z"]"#).unwrap();
    let selection = EditorSelection::new(
        vec![
            SelectionRange::new(4, 2),
            EditorSelection::cursor(7, Some(Assoc::Before), None, None),
            SelectionRange::new(10, 12),
        ],
        0,
    )
    .unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        selection,
        Extension::group([
            StateConfig::new(&[], true).into(),
            custom.clone(),
            custom,
            slot.of(base.clone()),
        ]),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let retained = view.state().clone();
    let initial = inspect(&retained);
    for row in include_str!("fixtures/utf16_view_selection_layers.jsonl").lines() {
        let mut want: Value = serde_json::from_str(row).unwrap();
        let name = want.as_object_mut().unwrap().remove("name").unwrap();
        let effect = match name.as_str().unwrap() {
            "base" => None,
            "combined" => Some(slot.reconfigure(
                Extension::group([base.clone(), overlay.clone()]).with_precedence(Precedence::High),
            )),
            "split-pair" => {
                let changes = ChangeSet::from_json(r#"[2,[0,"\udc00\n",""],10]"#).unwrap();
                view.dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&changes)),
                    ..Default::default()
                }])
                .unwrap();
                None
            }
            "native-main" => Some(slot.reconfigure(native.clone())),
            "removed" => Some(slot.reconfigure(Extension::default())),
            "restored" => Some(slot.reconfigure(base.clone())),
            _ => panic!("unknown snapshot {name}"),
        };
        if let Some(effect) = effect {
            view.dispatch(&[TransactionSpec {
                effects: &[effect],
                ..Default::default()
            }])
            .unwrap();
        }
        assert_eq!(inspect(view.state()), want, "{name}");
        assert_eq!(inspect(&retained), initial);
    }
}

#[test]
fn conflicting_draw_options_preserve_the_current_state() {
    let base = draw_selection(DrawSelectionOptions {
        ios_selection_handles: Some(false),
        ..Default::default()
    });
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd83d, 0xde00]),
        EditorSelection::single(1, 1),
        base,
    )
    .unwrap();
    let mut view = EditorView::new(state.clone());
    let effect = draw_selection(DrawSelectionOptions {
        ios_selection_handles: Some(true),
        ..Default::default()
    })
    .append();
    assert_eq!(
        view.dispatch(&[TransactionSpec {
            effects: &[effect],
            ..Default::default()
        }])
        .unwrap_err(),
        EditError::Configuration(ConfigurationError::InvalidFieldData),
    );
    assert!(view.state().same_snapshot(&state));
    let markers =
        draw_selection_markers(&state, SelectionPlatform::Default, &mut Geometry).unwrap();
    assert_eq!(
        markers.cursors,
        rectangle_markers_for_range(
            &mut Geometry,
            "cm-cursor cm-cursor-primary",
            state.selection().main()
        )
    );
    assert_eq!(markers.cursors[0].left, 11.0);
}
