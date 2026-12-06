use std::ops::Range;

use codemirror_state::{
    EditError,
    utf16::{EditorSelection, EditorState, StateConfig, Text, TextInput},
};
use serde_json::Value;

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn position(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

#[test]
fn unit_slice_output_matches_pinned_state_and_explicit_text_separators() {
    for line in include_str!("fixtures/utf16_slice_doc.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = EditorState::new_with_config(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            StateConfig::new(&units(&row["separator"]), false),
        )
        .unwrap();
        let alternative = units(&row["override"]);
        assert_eq!(state.line_break(), units(&row["lineBreak"]), "{name}");
        assert_eq!(state.to_json(), row["wire"].as_str().unwrap(), "{name}");
        for probe in row["probes"].as_array().unwrap() {
            let from = position(&probe[0]);
            let to = position(&probe[1]);
            assert_eq!(
                state.slice_doc(from..to).unwrap(),
                units(&probe[2]),
                "{name} at {from}..{to}"
            );
            assert_eq!(
                text.slice_units(from..to, &alternative).unwrap(),
                units(&probe[3]),
                "{name} override at {from}..{to}"
            );
        }
        for probe in row["clipped"].as_array().unwrap() {
            let from = serde_json::from_value::<isize>(probe[0].clone()).unwrap();
            let to = serde_json::from_value::<isize>(probe[1].clone()).unwrap();
            assert_eq!(
                state.slice_doc_clipped(from..to).unwrap(),
                units(&probe[2]),
                "{name} at clipped {from}..{to}"
            );
        }
        assert_eq!(
            state.slice_doc(0..text.len() + 1),
            Err(EditError::InvalidRange)
        );
        assert_eq!(
            text.slice_units(Range { start: 1, end: 0 }, &alternative),
            Err(EditError::InvalidRange)
        );
    }
}
