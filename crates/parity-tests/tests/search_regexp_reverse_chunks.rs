//! Replay linewise regex Find Previous at the pinned 10,000-unit window edges.

use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, Transaction,
    line_projection::editor_line_extension,
    search::{
        self, SearchAction, SearchActionResult, SearchOptions, SearchPanelInput, SearchQuery,
    },
};
use serde_json::{Value, json};

#[test]
fn linewise_find_previous_skips_a_split_scalar_at_the_scan_start() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/search_regexp_reverse_chunks.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let field = |name: &str| row[name].as_str().unwrap();
        let padding = usize::try_from(row["padding"].as_u64().unwrap()).unwrap();
        let raw = format!(
            "{}😀{}{}{}",
            if row["atStart"].as_bool().unwrap() {
                ""
            } else {
                "lead"
            },
            field("prefix"),
            "x".repeat(padding),
            field("suffix")
        );
        let caret = if row["wrap"].as_bool().unwrap() {
            0
        } else {
            raw.len()
        };
        let mut state = EditorState::with_extensions(
            raw,
            Extension::group([
                editor_line_extension(),
                search::extension(SearchOptions::default()),
            ]),
        )
        .unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&calls);
        let accept_once = row["acceptOnce"].as_bool().unwrap();
        let query = SearchQuery::new(
            field("query"),
            SearchOptions {
                regexp: true,
                case_sensitive: true,
                ..SearchOptions::default()
            },
        )
        .unwrap()
        .with_test(move |matched, _| {
            let mut calls = record.lock().unwrap();
            calls.push(json!([
                matched.text,
                [matched.range.start, matched.range.end]
            ]));
            !accept_once || calls.len() == 1
        });
        state
            .update(
                Transaction::default()
                    .with_selection(EditorSelection::single(caret, caret))
                    .with_effects([search::set_search_query(query)]),
            )
            .unwrap();
        let (handled, event) =
            match SearchAction::FindPrevious.run(&state, SearchPanelInput::Missing) {
                SearchActionResult::Update(tx) => {
                    let event = tx.user_event().map(str::to_owned);
                    state.update(tx).unwrap();
                    (true, event)
                }
                SearchActionResult::Unhandled => (false, None),
                result => panic!("{}: unexpected action result {result:?}", field("name")),
            };
        let selection = state.selection().main();
        let actual = json!({"calls": *calls.lock().unwrap(), "handled": handled,
            "selection": [selection.anchor(), selection.head()], "event": event});
        let expected = json!({"calls": row["calls"], "handled": row["handled"],
            "selection": row["selection"], "event": row["event"]});
        if actual != expected {
            mismatches.push(format!(
                "{}: expected {expected}, got {actual}",
                field("name")
            ));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
