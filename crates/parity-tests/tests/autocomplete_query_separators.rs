//! Replay the pinned browser capture from `fixtures/autocomplete_query_separators.mjs`.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionSession, CompletionStatus, SourceId,
        SourceResult,
    },
};
use serde_json::{Value, json};

fn snapshot(session: &CompletionSession) -> Value {
    let status = match session.status() {
        CompletionStatus::Inactive => None,
        CompletionStatus::Pending => Some("pending"),
        CompletionStatus::Active => Some("active"),
    };
    let options = session.options().unwrap();
    let labels: Vec<_> = options.iter().map(|row| &row.item.label).collect();
    json!([status, labels])
}

fn replay(mode: &str) {
    for row in include_str!("fixtures/autocomplete_query_separators.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["mode"] == mode)
    {
        let config = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into()));
        let mut state = EditorState::create(row["doc"].as_str().unwrap(), None, config).unwrap();
        let end = state.text().len();
        state
            .update(Transaction::default().with_selection(EditorSelection::single(end, end)))
            .unwrap();
        let mut session =
            CompletionSession::new(&state, CompletionConfig::default(), [SourceId(1)]);
        assert!(session.start_completion(Duration::ZERO));
        let [query] = session
            .take_queries(Duration::from_millis(50))
            .try_into()
            .unwrap();
        let insert = row["insert"].as_str().unwrap();
        let expected_query = format!("é{insert}");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let check = Arc::clone(&seen);
        let label = CompletionItem::new(row["label"].as_str().unwrap());
        let result = SourceResult::new(0, [label]).with_valid_for(move |query, _, _| {
            check.lock().unwrap().push(query.to_owned());
            query == expected_query
        });
        assert!(
            session
                .finish_query(&query, Some(result), Duration::from_millis(50))
                .unwrap()
        );
        let separator = &row["separator"];
        assert_eq!(
            snapshot(&session),
            row["initial"],
            "initial {mode} {separator}"
        );
        if mode == "reuse" {
            let changes = state.changes([(end..end, insert)]).unwrap();
            let desc = changes.desc(end).unwrap();
            let next = desc.new_length();
            state
                .update(
                    Transaction::new(changes).with_selection(EditorSelection::single(next, next)),
                )
                .unwrap();
            session
                .update(
                    &state,
                    &desc,
                    true,
                    Some("input.type"),
                    Duration::from_millis(51),
                )
                .unwrap();
        }
        assert_eq!(
            json!(*seen.lock().unwrap()),
            row["validFor"],
            "validFor {separator}"
        );
        assert_eq!(snapshot(&session), row["final"], "final {mode} {separator}");
        let further_calls = session.take_queries(Duration::from_millis(1000)).len();
        assert_eq!(
            json!(1 + further_calls),
            row["calls"],
            "calls {mode} {separator}"
        );
    }
}

#[test]
fn ranks_against_the_configured_query_text() {
    replay("rank");
}

#[test]
fn reuses_results_with_the_configured_query_text() {
    replay("reuse");
}
