//! Pinned Commands and View character traversal with fixed left-to-right direction.
//! Replay `fixtures/commands_undirectional_subword.mjs` with the offline archive root.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, SelectionRange, Text,
    commands::{
        cursor_subword_backward, cursor_subword_forward, select_line, select_subword_backward,
        select_subword_forward,
    },
    line_projection::splits_crlf,
};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/commands_undirectional_subword.jsonl");

fn number(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn selection(value: &Value) -> EditorSelection {
    let ranges = value["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|range| {
            let (anchor, head) = (number(&range[0]), number(&range[1]));
            if range[2] == true {
                EditorSelection::undirectional_range(anchor, head)
            } else {
                SelectionRange::new(anchor, head)
            }
        })
        .collect();
    EditorSelection::new(ranges, number(&value["main"])).unwrap()
}

fn snapshot(selection: &EditorSelection, source: &str, name: &str) -> Value {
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
    json!({"main": selection.main_index(), "ranges": ranges})
}

fn rows() -> impl Iterator<Item = Value> {
    FIXTURE
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

fn check(row: &Value) {
    let command = row["command"].as_str().unwrap();
    let name = format!("{}: {command}", row["name"].as_str().unwrap());
    let source = row["source"].as_str().unwrap();
    let mut state = EditorState::create_from_text(
        Text::new(source),
        Some(selection(&row["initial"])),
        ALLOW_MULTIPLE_SELECTIONS.of(true),
    )
    .unwrap();
    if row["selectLine"] == true {
        state.update(select_line(&state).unwrap().unwrap()).unwrap();
    }
    assert_eq!(
        snapshot(state.selection(), source, &name),
        row["before"],
        "{name}: input"
    );
    let edit = match command {
        "selectSubwordBackward" => select_subword_backward,
        "selectSubwordForward" => select_subword_forward,
        "cursorSubwordBackward" => cursor_subword_backward,
        "cursorSubwordForward" => cursor_subword_forward,
        _ => panic!("unexpected command: {command}"),
    }(&state)
    .unwrap();
    assert_eq!(edit.is_some(), row["handled"] == true, "{name}: handled");
    if let Some(edit) = edit {
        assert!(edit.changes().is_empty(), "{name}: selection only");
        assert_eq!(edit.user_event(), row["event"].as_str(), "{name}: event");
        assert_eq!(
            edit.scroll_into_view(),
            row["scroll"] == true,
            "{name}: scroll"
        );
        state.update(edit).unwrap();
    }
    assert_eq!(state.text().as_str(), source, "{name}: original bytes");
    assert_eq!(
        snapshot(state.selection(), source, &name),
        row["after"],
        "{name}: result"
    );
}

#[test]
fn backward_subword_extends_from_the_low_edge_of_undirectional_ranges() {
    for row in rows().filter(|row| row["command"] == "selectSubwordBackward") {
        check(&row);
    }
}

#[test]
fn forward_subword_extension_and_cursor_collapse_keep_their_direction() {
    for row in rows().filter(|row| row["command"] != "selectSubwordBackward") {
        check(&row);
    }
}
