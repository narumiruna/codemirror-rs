//! Pinned commands 6.11.2 and state 6.7.6, with scripted hard-line geometry.
//! Replay: `node crates/parity-tests/tests/fixtures/commands_undirectional_line_selection.mjs <archives>`.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, SelectionRange, Text,
    commands::{
        select_char_backward_logical, select_char_forward_logical, select_line,
        select_line_boundary_backward, select_line_boundary_forward, select_line_down,
        select_line_end, select_line_start, select_line_up,
    },
    line_projection::{editor_line_extension, splits_crlf},
};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/commands_undirectional_line_selection.jsonl");

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn selection(value: &Value) -> EditorSelection {
    let ranges = value["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|range| {
            let (anchor, head) = (byte(&range[0]), byte(&range[1]));
            if range[2] == true {
                EditorSelection::undirectional_range(anchor, head)
            } else {
                SelectionRange::new(anchor, head)
            }
        })
        .collect();
    EditorSelection::new(ranges, byte(&value["main"])).unwrap()
}

fn check_selection(selection: &EditorSelection, expected: &Value, source: &str, name: &str) {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|range| {
            for at in [range.anchor(), range.head()] {
                assert!(
                    source.is_char_boundary(at) && !splits_crlf(source, at),
                    "{name}: {at}"
                );
            }
            json!([range.anchor(), range.head(), range.undirectional()])
        })
        .collect();
    assert_eq!(
        json!({"main": selection.main_index(), "ranges": ranges}),
        *expected,
        "{name}"
    );
}

#[test]
fn hard_line_extension_chooses_the_pinned_edge_of_an_undirectional_range() {
    for line in FIXTURE.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let command = row["command"].as_str().unwrap();
        let name = format!("{}: {command}", row["name"].as_str().unwrap());
        let source = row["source"].as_str().unwrap();
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(selection(&row["initial"])),
            Extension::group([ALLOW_MULTIPLE_SELECTIONS.of(true), editor_line_extension()]),
        )
        .unwrap();
        if row["selectLine"] == true {
            let edit = select_line(&state).unwrap().unwrap();
            assert!(edit.changes().is_empty(), "{name}: select_line");
            state.update(edit).unwrap();
        }
        check_selection(state.selection(), &row["before"], source, &name);
        let edit = match command {
            "selectLineUp" => select_line_up,
            "selectLineDown" => select_line_down,
            "selectLineStart" => select_line_start,
            "selectLineEnd" => select_line_end,
            "selectLineBoundaryBackward" => select_line_boundary_backward,
            "selectLineBoundaryForward" => select_line_boundary_forward,
            "selectCharBackwardLogical" => select_char_backward_logical,
            "selectCharForwardLogical" => select_char_forward_logical,
            _ => panic!("unexpected command: {command}"),
        }(&state)
        .unwrap();
        assert_eq!(edit.is_some(), row["handled"] == true, "{name}");
        if let Some(edit) = edit {
            assert!(edit.changes().is_empty(), "{name}: selection only");
            assert_eq!(edit.user_event(), row["event"].as_str(), "{name}");
            assert_eq!(edit.scroll_into_view(), row["scroll"] == true, "{name}");
            state.update(edit).unwrap();
        }
        assert_eq!(state.text().as_str(), source, "{name}: original bytes");
        check_selection(state.selection(), &row["after"], source, &name);
    }
}
