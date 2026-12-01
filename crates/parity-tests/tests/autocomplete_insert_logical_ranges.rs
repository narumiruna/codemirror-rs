//! Replay `fixtures/autocomplete_insert_logical_ranges.mjs` against the native helper.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    SelectionRange, Text, autocomplete::insert_completion_text,
};
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

#[test]
fn completion_compares_logical_ranges_without_rewriting_untouched_breaks() {
    let mut failures = Vec::new();
    for line in include_str!("fixtures/autocomplete_insert_logical_ranges.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mut extensions = vec![ALLOW_MULTIPLE_SELECTIONS.of(true)];
        if let Some(separator) = row["separator"].as_str() {
            extensions.push(LINE_SEPARATOR.of(separator.into()));
        }
        let heads = row["heads"].as_array().unwrap();
        let selection = EditorSelection::new(
            heads
                .iter()
                .map(|head| SelectionRange::new(offset(head), offset(head)))
                .collect(),
            offset(&row["main"]),
        )
        .unwrap();
        let mut state = EditorState::create_from_text(
            Text::new(row["source"].as_str().unwrap()),
            Some(selection),
            Extension::group(extensions),
        )
        .unwrap();
        let [from, to] = serde_json::from_value::<[usize; 2]>(row["range"].clone()).unwrap();
        let tx = insert_completion_text(&state, from..to, row["insert"].as_str().unwrap()).unwrap();
        let changes: Vec<_> = tx
            .changes()
            .changes()
            .map(|(range, insert)| json!([range.start, range.end, insert]))
            .collect();
        let event = tx.user_event().map(str::to_owned);
        let scroll = tx.scroll_into_view();
        state.update(tx).unwrap();
        let after: Vec<_> = state
            .selection()
            .ranges()
            .iter()
            .map(|range| range.head())
            .collect();
        let actual = json!([
            changes,
            state.text().as_str(),
            after,
            state.selection().main_index(),
            event,
            scroll
        ]);
        let expected = json!([
            row["changes"],
            row["output"],
            row["after"],
            row["afterMain"],
            row["event"],
            row["scroll"]
        ]);
        if actual != expected {
            failures.push(format!(
                "{}: expected {expected}, got {actual}",
                row["name"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
