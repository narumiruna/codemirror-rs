//! Replay multiline Find Previous when a chunk starts inside a UTF-16 pair.

use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, Transaction,
    language::line_projection::editor_line_extension,
    search::{SearchOptions, SearchQuery, extension, find_previous, set_search_query},
};
use serde_json::{Value, json};

#[test]
fn multiline_find_previous_respects_a_split_window_start() {
    let mut failures = Vec::new();
    for line in include_str!("fixtures/search_regexp_multiline_reverse_cut.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let source = format!(
            "lead😀{}{}{}",
            row["after"].as_str().unwrap(),
            "x".repeat(row["padding"].as_u64().unwrap().try_into().unwrap()),
            row["suffix"].as_str().unwrap(),
        );
        let at = if row["wrap"].as_bool().unwrap() {
            0
        } else {
            source.len()
        };
        let mut state = EditorState::with_extensions(
            &source,
            Extension::group([editor_line_extension(), extension(SearchOptions::default())]),
        )
        .unwrap();
        let accept_once = row["acceptOnce"].as_bool().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let query = SearchQuery::new(
            row["pattern"].as_str().unwrap(),
            SearchOptions {
                regexp: true,
                case_sensitive: true,
                ..SearchOptions::default()
            },
        )
        .unwrap()
        .with_test({
            let calls = calls.clone();
            move |hit, _| {
                let mut calls = calls.lock().unwrap();
                calls.push(json!([hit.text, hit.range.start, hit.range.end]));
                !accept_once || calls.len() == 1
            }
        });
        state
            .update(
                Transaction::default()
                    .with_selection(EditorSelection::single(at, at))
                    .with_effects([set_search_query(query)]),
            )
            .unwrap();
        let transaction = find_previous(&state);
        let selection = transaction
            .as_ref()
            .and_then(Transaction::selection)
            .unwrap_or_else(|| state.selection())
            .main();
        let actual = json!({
            "calls": *calls.lock().unwrap(),
            "handled": transaction.is_some(),
            "selection": [selection.anchor(), selection.head()],
            "event": transaction.as_ref().and_then(Transaction::user_event),
        });
        let expected = json!({
            "calls": row["calls"],
            "handled": row["handled"],
            "selection": row["selection"],
            "event": row["event"],
        });
        if actual != expected {
            failures.push(format!("{id}: expected {expected}, got {actual}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
