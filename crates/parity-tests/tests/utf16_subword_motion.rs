//! Replay pinned unit subword motion from `fixtures/utf16_subword_motion.mjs`.

use std::sync::Arc;

use codemirror_rs::{
    Assoc, Transaction,
    utf16::{
        EditorSelection, EditorState, StateConfig, Text, TextInput,
        commands::{cursor_subword_logical, select_subword_logical},
    },
};
use serde_json::{Value, json};

type RangeSnapshot = (usize, usize, i8, Option<u8>, Option<f64>, bool);

fn selection(value: &Value) -> EditorSelection {
    let ranges: Vec<RangeSnapshot> = serde_json::from_value(value["ranges"].clone()).unwrap();
    let ranges = ranges
        .into_iter()
        .map(|(anchor, head, assoc, bidi, goal, undirectional)| {
            let side = match assoc {
                -1 => Some(Assoc::Before),
                1 => Some(Assoc::After),
                0 => None,
                _ => panic!("invalid association"),
            };
            if undirectional {
                EditorSelection::undirectional_range(anchor, head)
            } else {
                EditorSelection::range(anchor, head, goal, bidi, side)
            }
        })
        .collect();
    EditorSelection::new(ranges, value["main"].as_u64().unwrap() as usize).unwrap()
}

fn show(selection: &EditorSelection) -> Value {
    let ranges: Vec<RangeSnapshot> = selection
        .ranges()
        .iter()
        .map(|range| {
            let side = match range.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            (
                range.anchor(),
                range.head(),
                side,
                range.bidi_level(),
                range.goal_column(),
                range.undirectional(),
            )
        })
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

#[test]
fn logical_subword_motion_matches_pinned_commands() {
    for row in include_str!("fixtures/utf16_subword_motion.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let separator: Option<Vec<u16>> = serde_json::from_value(row["separator"].clone()).unwrap();
        let mut config = StateConfig::new(separator.as_deref().unwrap_or_default(), true)
            .with_read_only(row["readOnly"] == true);
        if let Some((before, units)) =
            serde_json::from_value::<Option<(usize, Vec<u16>)>>(row["wordBefore"].clone()).unwrap()
        {
            let units: Arc<[u16]> = units.into();
            config = config
                .with_word_characters(move |_state, pos| (pos < before).then(|| units.clone()));
        }
        let initial = EditorState::new_with_config(
            TextInput::Text(&text),
            selection(&row["initial"]),
            config,
        )
        .unwrap();
        assert_eq!(show(initial.selection()), row["initial"], "{name}");
        for (path_index, path) in row["replay"].as_array().unwrap().iter().enumerate() {
            let mut state = initial.clone();
            for (index, step) in path.as_array().unwrap().iter().enumerate() {
                let command = step["command"].as_str().unwrap();
                let context = format!("{name}, path {path_index}, step {index}: {command}");
                let plan = match command {
                    "cursorSubwordForward" => cursor_subword_logical(&state, Assoc::After),
                    "cursorSubwordBackward" => cursor_subword_logical(&state, Assoc::Before),
                    "selectSubwordForward" => select_subword_logical(&state, Assoc::After),
                    "selectSubwordBackward" => select_subword_logical(&state, Assoc::Before),
                    _ => panic!("unexpected replay command: {command}"),
                }
                .unwrap();
                let expected = &step["dispatch"];
                assert_eq!(plan.is_none(), expected.is_null(), "{context}: dispatch");
                let Some(plan) = plan else { continue };
                assert_eq!(
                    serde_json::from_str::<Value>(&plan.changes.to_json()).unwrap(),
                    expected["changes"],
                    "{context}: text changes"
                );
                assert_eq!(
                    show(plan.selection.as_ref().unwrap()),
                    expected["selection"],
                    "{context}: planned selection"
                );
                let transaction = state.resolve_transaction(&[plan.as_spec()]).unwrap();
                assert_eq!(
                    json!(transaction.scroll_into_view),
                    expected["scroll"],
                    "{context}: reveal"
                );
                let applied = transaction.apply(&state).unwrap();
                assert_eq!(
                    json!(applied.annotation(Transaction::user_event_annotation())),
                    expected["event"],
                    "{context}: user event"
                );
                assert!(applied.inverse.is_empty(), "{context}: inverse");
                assert_eq!(applied.state.text(), &text, "{context}: unchanged text");
                assert_eq!(
                    show(applied.state.selection()),
                    expected["selection"],
                    "{context}: applied selection"
                );
                state = applied.state;
            }
        }
    }
}
