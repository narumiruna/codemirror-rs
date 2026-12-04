use std::sync::Arc;

use codemirror_rs::{
    EditError, Precedence, RangeValue,
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, RangeSet, Text, TextInput,
        TransactionSpec,
    },
    view::{
        MarkDecoration,
        bidi::{
            BidiIsolate, BidiSpan, Direction, UNIT_BIDI_ISOLATED_RANGES, line_bidi_spans_utf16,
            line_isolates_utf16,
        },
    },
};
use serde_json::{Value, json};

fn direction(value: &Value) -> Option<Direction> {
    match value.as_u64() {
        None => None,
        Some(0) => Some(Direction::Ltr),
        Some(1) => Some(Direction::Rtl),
        other => panic!("invalid direction: {other:?}"),
    }
}

fn source(layer: &Value) -> Extension {
    let marks = layer
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let from = serde_json::from_value(row[0].clone()).unwrap();
            let to = serde_json::from_value(row[1].clone()).unwrap();
            let inclusive = row[3].as_bool().unwrap();
            let mark = MarkDecoration::new("x")
                .with_bidi_direction(direction(&row[2]))
                .with_inclusive_edges(inclusive, inclusive);
            RangeValue::range(mark, from, to)
        })
        .collect();
    UNIT_BIDI_ISOLATED_RANGES.of(Arc::new(RangeSet::of(marks, true).unwrap()))
}

fn encode(isolates: &[BidiIsolate]) -> Vec<Value> {
    isolates
        .iter()
        .map(|i| {
            json!([
                i.from,
                i.to,
                i.direction.map(|d| u8::from(d == Direction::Rtl)),
                encode(&i.inner)
            ])
        })
        .collect()
}

#[test]
fn layered_isolates_and_line_order_match_the_pinned_view() {
    for line in include_str!("fixtures/unit_bidi_layers.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = &case["name"];
        let lines: Vec<Vec<u16>> = serde_json::from_value(case["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let first = source(&case["layers"][0]);
        let second = source(&case["layers"][1]);
        let order = Compartment::new();
        let before = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([first, order.of(second.clone())]),
        )
        .unwrap();
        let after = before
            .prepare_transaction(&[TransactionSpec {
                effects: &[order.reconfigure(second.with_precedence(Precedence::High))],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        for step in case["steps"].as_array().unwrap() {
            let swap = step["swap"].as_bool().unwrap();
            let state = if swap { &after } else { &before };
            let n = serde_json::from_value(step["n"].clone()).unwrap();
            let actual = line_isolates_utf16(state, n).unwrap();
            assert_eq!(
                json!(encode(&actual)),
                step["isolates"],
                "{name}, line {n}, swap {swap}"
            );
            let spans = line_bidi_spans_utf16(state, n, direction(&step["dir"]).unwrap()).unwrap();
            let spans = spans
                .iter()
                .map(|v| [v.from, v.to, v.level])
                .collect::<Vec<_>>();
            assert_eq!(json!(spans), step["spans"], "{name}, line {n}, swap {swap}");
        }
    }
}

#[test]
fn long_lines_return_trivial_order_before_projecting_isolates() {
    let units = vec![0x05d0; 4097];
    let mark = MarkDecoration::new("isolate");
    let ranges = (0..65)
        .map(|i| RangeValue::range(mark.clone(), i, 4097))
        .collect();
    let extension = UNIT_BIDI_ISOLATED_RANGES.of(Arc::new(RangeSet::of(ranges, false).unwrap()));
    let state = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap();
    assert_eq!(line_isolates_utf16(&state, 1), Err(EditError::InvalidRange));
    assert_eq!(
        line_bidi_spans_utf16(&state, 1, Direction::Rtl),
        Ok(vec![BidiSpan {
            from: 0,
            to: 4097,
            level: 0
        }])
    );
    assert_eq!(
        line_bidi_spans_utf16(&state, 2, Direction::Rtl),
        Err(EditError::InvalidRange)
    );
}
