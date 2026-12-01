//! Pinned commands 6.11.2 and state 6.7.6, without view geometry.
//! Replay: `node crates/parity-tests/tests/fixtures/commands_logical_char.mjs <archives>`.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditorSelection, EditorState, Extension, READ_ONLY, Text,
    commands::{
        cursor_char_backward_logical, cursor_char_forward_logical, select_char_backward_logical,
        select_char_forward_logical,
    },
    line_projection::{editor_line_extension, splits_crlf},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn selection(value: &Value) -> EditorSelection {
    let ranges = value["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|range| {
            let (anchor, head) = (byte(&range["anchor"]), byte(&range["head"]));
            if range["undirectional"] == true {
                EditorSelection::undirectional_range(anchor, head)
            } else {
                let assoc = match range["assoc"].as_i64().unwrap() {
                    -1 => Some(Assoc::Before),
                    0 => None,
                    1 => Some(Assoc::After),
                    other => panic!("unexpected association: {other}"),
                };
                let bidi = range["bidi"].as_u64().map(|n| u8::try_from(n).unwrap());
                EditorSelection::range(anchor, head, range["goal"].as_f64(), bidi, assoc)
            }
        })
        .collect();
    EditorSelection::new(ranges, byte(&value["main"])).unwrap()
}

fn snapshot(state: &EditorState) -> Value {
    let ranges: Vec<_> = state
        .selection()
        .ranges()
        .iter()
        .map(|range| {
            let source = state.text().as_str();
            for pos in [range.anchor(), range.head()] {
                assert!(source.is_char_boundary(pos) && !splits_crlf(source, pos));
            }
            let assoc = match range.assoc() {
                Some(Assoc::Before) => -1,
                None => 0,
                Some(Assoc::After) => 1,
            };
            json!({"anchor": range.anchor(), "head": range.head(), "assoc": assoc,
                "bidi": range.bidi_level(), "goal": range.goal_column(),
                "undirectional": range.undirectional()})
        })
        .collect();
    json!({"main": state.selection().main_index(), "ranges": ranges})
}

#[test]
fn oracle_logical_character_motion() {
    for line in include_str!("fixtures/commands_logical_char.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(selection(&row["before"])),
            Extension::group([
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                READ_ONLY.of(row["readOnly"].as_bool().unwrap()),
                editor_line_extension(),
            ]),
        )
        .unwrap();
        assert_eq!(snapshot(&state), row["before"], "{name}: initial selection");
        for step in row["steps"].as_array().unwrap() {
            let command = step["command"].as_str().unwrap();
            let edit = match command {
                "forward" => cursor_char_forward_logical,
                "backward" => cursor_char_backward_logical,
                "extendForward" => select_char_forward_logical,
                "extendBackward" => select_char_backward_logical,
                _ => panic!("unexpected command: {command}"),
            }(&state)
            .unwrap();
            assert_eq!(edit.is_some(), step["handled"] == true, "{name}: handled");
            if let Some(edit) = edit {
                assert!(edit.changes().is_empty(), "{name}: selection only");
                assert_eq!(edit.user_event(), step["event"].as_str(), "{name}");
                assert_eq!(edit.scroll_into_view(), step["scroll"] == true, "{name}");
                state.update(edit).unwrap();
            }
            assert_eq!(state.text().as_str(), source, "{name}: original bytes");
            assert_eq!(snapshot(&state), step["after"], "{name}: {command}");
        }
    }
}
