//! Pinned `@codemirror/commands` 6.11.2 with `@codemirror/language` 6.13.1.
//! Replay: `node crates/parity-tests/tests/fixtures/commands_matching_bracket_scan.mjs <archives>`.

use codemirror_rs::{
    EditorSelection, EditorState, Transaction,
    commands::{cursor_matching_bracket, select_matching_bracket},
    line_projection::editor_line_extension,
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/commands_matching_bracket_scan.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

fn number(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn check(case: Value) {
    let field = |name: &str| case[name].as_str().unwrap();
    let command = field("command");
    let name = format!("{}: {command}", field("name"));
    let source = [
        field("prefix"),
        &field("unit").repeat(number(&case["count"])),
        field("suffix"),
    ]
    .concat();
    let (anchor, head) = (number(&case["before"][0]), number(&case["before"][1]));
    let mut state = EditorState::with_extensions(&source, editor_line_extension()).unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(anchor, head)))
        .unwrap();
    let edit = match command {
        "cursorMatchingBracket" => cursor_matching_bracket,
        "selectMatchingBracket" => select_matching_bracket,
        _ => panic!("unexpected command: {command}"),
    }(&state)
    .unwrap();
    assert_eq!(edit.is_some(), case["handled"] == true, "{name}: handled");
    if let Some(edit) = edit {
        assert!(edit.changes().is_empty(), "{name}: selection only");
        assert_eq!(edit.user_event(), case["event"].as_str(), "{name}: event");
        assert_eq!(
            edit.scroll_into_view(),
            case["scroll"] == true,
            "{name}: scroll"
        );
        state.update(edit).unwrap();
    }
    assert_eq!(state.text().as_str(), source, "{name}: original bytes");
    let range = state.selection().main();
    assert_eq!(
        json!([range.anchor(), range.head()]),
        case["after"],
        "{name}"
    );
}

#[test]
fn matching_bracket_counts_utf16_and_logical_line_breaks() {
    for case in cases().filter(|case| case["handled"] == true) {
        check(case);
    }
}

#[test]
fn matching_bracket_stops_before_the_next_chunk_over_the_limit() {
    for case in cases().filter(|case| case["handled"] == false) {
        check(case);
    }
}
