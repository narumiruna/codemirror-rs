//! Replay the pinned browser capture from `fixtures/autocomplete_insert_rebase.mjs`.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, SelectionRange,
    autocomplete::insert_completion_text,
};
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn replay(name: &str) {
    let row = include_str!("fixtures/autocomplete_insert_rebase.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == name)
        .unwrap();
    let carets = row["carets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|at| SelectionRange::new(offset(at), offset(at)))
        .collect();
    let selection = EditorSelection::new(carets, offset(&row["main"])).unwrap();
    let mut state = EditorState::create(
        row["doc"].as_str().unwrap(),
        Some(selection),
        ALLOW_MULTIPLE_SELECTIONS.of(true),
    )
    .unwrap();
    let transaction = insert_completion_text(
        &state,
        offset(&row["from"])..offset(&row["to"]),
        row["insert"].as_str().unwrap(),
    )
    .unwrap();
    let changes: Vec<_> = transaction
        .changes()
        .changes()
        .map(|(range, text)| json!([range.start, range.end, text]))
        .collect();
    assert_eq!(json!(changes), row["changes"], "{name}");
    state.update(transaction).unwrap();
    assert_eq!(json!(state.text().as_str()), row["output"], "{name}");
    let after: Vec<_> = state
        .selection()
        .ranges()
        .iter()
        .map(|range| {
            assert!(range.is_empty());
            range.head()
        })
        .collect();
    assert_eq!(json!(after), row["after"], "{name}");
    assert_eq!(
        json!(state.selection().main_index()),
        row["afterMain"],
        "{name}"
    );
}

#[test]
fn mirrors_a_range_after_the_caret_at_the_same_utf16_offset() {
    replay("range after caret");
}

#[test]
fn mirrors_a_range_before_the_caret_at_the_same_utf16_offset() {
    replay("range before caret");
}

#[test]
fn mirrors_a_zero_width_range_at_the_same_utf16_offset() {
    replay("zero-width range after caret");
}
