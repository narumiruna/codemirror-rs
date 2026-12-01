use std::time::Duration;

use codemirror_rs::{
    EditorSelection, EditorState, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionQuery, CompletionSession, CompletionStatus,
        SourceId, SourceResult,
    },
};
use serde_json::{Value, json};

fn status(session: &CompletionSession) -> Option<&'static str> {
    match session.status() {
        CompletionStatus::Inactive => None,
        CompletionStatus::Pending => Some("pending"),
        CompletionStatus::Active => Some("active"),
    }
}

fn call(query: &CompletionQuery) -> Value {
    json!([
        query.state().text().as_str(),
        query.position,
        query.explicit
    ])
}

fn result(label: &str) -> SourceResult {
    let mut result = SourceResult::new(0, [CompletionItem::new(label)]);
    result.filter = false;
    result
}

fn replay(running: bool) {
    for line in include_str!("fixtures/autocomplete_programmatic_edit.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["running"] != running {
            continue;
        }
        let name = row["name"].as_str().unwrap();
        let position = serde_json::from_value::<usize>(row["position"].clone()).unwrap();
        let mut state = EditorState::new(row["doc"].as_str().unwrap());
        let selection = EditorSelection::single(position, position);
        state
            .update(Transaction::default().with_selection(selection.clone()))
            .unwrap();
        let config = CompletionConfig {
            typing_delay: Duration::from_millis(80),
            ..CompletionConfig::default()
        };
        let mut session = CompletionSession::new(&state, config, [SourceId(1)]);
        assert!(session.start_completion(Duration::ZERO));
        let now = Duration::from_millis(if running { 55 } else { 0 });
        let first = session.take_queries(now).pop();
        assert_eq!(first.is_some(), running, "{name}");
        let mut calls: Vec<_> = first.iter().map(call).collect();
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let changes = state.changes([(from..to, insert)]).unwrap();
        let desc = changes.desc(state.text().len()).unwrap();
        let set_selection = row["select"] == true;
        let mut transaction = Transaction::new(changes);
        if set_selection {
            transaction = transaction.with_selection(selection);
        }
        state.update(transaction).unwrap();
        session
            .update(&state, &desc, set_selection, None, now)
            .unwrap();
        let aborted = usize::from(first.as_ref().is_some_and(CompletionQuery::is_cancelled));
        assert_eq!(
            json!([
                state.text().as_str(),
                state.selection().main().range().start,
                status(&session),
                aborted
            ]),
            row["after"],
            "{name}"
        );
        if let Some(query) = first {
            assert!(
                !session
                    .finish_query(&query, Some(result("stale")), now)
                    .unwrap(),
                "{name}"
            );
        }
        let later = now + Duration::from_millis(90);
        for query in session.take_queries(later) {
            calls.push(call(&query));
            assert!(
                session
                    .finish_query(&query, Some(result("fresh")), later)
                    .unwrap()
            );
        }
        assert_eq!(json!(calls), row["calls"], "{name}");
        assert_eq!(json!(status(&session)), row["status"], "{name}");
        let labels: Vec<_> = session
            .options()
            .unwrap()
            .into_iter()
            .map(|row| &row.item.label)
            .collect();
        assert_eq!(json!(labels), row["labels"], "{name}");
    }
}

#[test]
fn programmatic_edit_preserves_or_resets_queued_provider() {
    replay(false);
}

#[test]
fn programmatic_edit_aborts_inflight_provider_and_retries_only_when_pending() {
    replay(true);
}
