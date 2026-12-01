//! Compare the initial text-row projection with the pinned Chromium gutter trace.

use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditorState, Extension, Precedence,
    view::gutters::{
        GUTTER_LINE_CLASS, GutterConfig, GutterMarker, GutterMarkerSet, GutterSide,
        LINE_NUMBER_MARKERS, LineNumberConfig, gutter, gutter_slots, line_numbers,
    },
};
use serde_json::{Value, json};

type Calls = Arc<Mutex<Vec<Value>>>;

fn marker_set(from: usize, marker: GutterMarker) -> Arc<GutterMarkerSet> {
    Arc::new(GutterMarkerSet::of(vec![marker.at(from)], false).unwrap())
}

fn classes(markers: &[GutterMarker]) -> impl Iterator<Item = &str> {
    markers
        .iter()
        .map(|marker| marker.element_class.as_str())
        .filter(|class| !class.is_empty())
}

fn element(markers: &[GutterMarker]) -> Value {
    let text: String = markers
        .iter()
        .filter_map(|m| m.content.as_deref())
        .collect();
    json!([text, classes(markers).collect::<Vec<_>>()])
}

fn custom(calls: &Calls, name: &'static str, side: GutterSide) -> Extension {
    let (markers, spacer, line) = (calls.clone(), calls.clone(), calls.clone());
    gutter(GutterConfig {
        class: name.into(),
        side,
        markers: Some(Arc::new(move |state| {
            markers.lock().unwrap().push(json!(["markers", name]));
            let from = state.text().line(3).unwrap().range.start;
            vec![marker_set(
                from,
                GutterMarker::class(format!("local-{name}")),
            )]
        })),
        spacer: Some(Arc::new(move |_| {
            spacer.lock().unwrap().push(json!(["spacer", name]));
            GutterMarker::text("WW")
        })),
        line_marker: Some(Arc::new(move |_, line_info, others| {
            let mut calls = line.lock().unwrap();
            calls.push(json!([
                "line",
                name,
                line_info.number,
                line_info.range.start,
                classes(others).collect::<Vec<_>>()
            ]));
            (side != GutterSide::Before || line_info.number != 2)
                .then(|| GutterMarker::text(format!("{name}:{}", calls.len())))
        })),
        ..GutterConfig::default()
    })
}

#[test]
fn pinned_gutter_callbacks_run_in_extension_order_for_each_line() {
    let calls = Calls::default();
    let format_calls = calls.clone();
    let state = EditorState::with_extensions(
        "a😀\n\nlast",
        Extension::group([
            line_numbers(LineNumberConfig {
                format_number: Some(Arc::new(move |number, _| {
                    let mut calls = format_calls.lock().unwrap();
                    calls.push(json!(["format", number]));
                    format!("n{number}:{}", calls.len())
                })),
            }),
            custom(&calls, "before", GutterSide::Before),
            custom(&calls, "after", GutterSide::After).with_precedence(Precedence::High),
            LINE_NUMBER_MARKERS.of(marker_set(
                6,
                GutterMarker {
                    element_class: "override".into(),
                    content: Some("empty".into()),
                },
            )),
            GUTTER_LINE_CLASS.of(marker_set(7, GutterMarker::class("shared"))),
        ]),
    )
    .unwrap();
    let slots: Vec<_> = gutter_slots(&state, 1..=3)
        .unwrap()
        .into_iter()
        .map(|slot| {
            let side = match slot.side {
                GutterSide::Before => "before",
                GutterSide::After => "after",
            };
            json!({
                "side": side,
                "class": slot.class,
                "spacer": element(std::slice::from_ref(slot.spacer.as_ref().unwrap())),
                "rows": slot.rows.iter().map(|row| element(&row.markers)).collect::<Vec<_>>(),
            })
        })
        .collect();
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/view_gutter_line_order.jsonl")).unwrap();
    assert_eq!(json!(*calls.lock().unwrap()), expected["calls"]);
    assert_eq!(json!(slots), expected["slots"]);
}
