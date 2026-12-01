use std::time::Duration;

use codemirror_rs::{
    EditorSelection, EditorState, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionSession, CompletionStatus, SourceId,
        SourceResult,
    },
};
use serde_json::{Value, json};

const CASES: &str = include_str!("fixtures/autocomplete_source_reconfigure.jsonl");

fn source_ids(ids: &str) -> impl Iterator<Item = SourceId> + '_ {
    ids.bytes().map(|id| SourceId(u64::from(id)))
}

fn replay(name: &str) {
    let expected = CASES
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == name)
        .unwrap();
    let config = CompletionConfig {
        typing_delay: Duration::from_millis(expected["typingDelay"].as_u64().unwrap()),
        ..CompletionConfig::default()
    };
    let mut state = EditorState::new("é ");
    state
        .update(Transaction::default().with_selection(EditorSelection::single(3, 3)))
        .unwrap();
    let initial = expected["initial"].as_str().unwrap();
    let mut session = CompletionSession::new(&state, config, source_ids(initial));
    let mut calls = Vec::new();
    let mut empty_reply = None;
    for (action, step) in expected["actions"]
        .as_array()
        .unwrap()
        .iter()
        .zip(expected["steps"].as_array().unwrap())
    {
        let now = Duration::from_millis(action[0].as_u64().unwrap());
        while let Some(due) = session.deadline().filter(|&due| due <= now) {
            for query in session.take_queries(due) {
                let id = char::from(u8::try_from(query.source().0).unwrap());
                calls.push(json!([
                    id,
                    due.as_millis(),
                    query.state().text().as_str(),
                    query.explicit
                ]));
                if initial == "a" && calls.len() == 1 {
                    empty_reply = Some(query);
                } else {
                    let result =
                        SourceResult::new(3, [CompletionItem::new(format!("foobar-{id}"))]);
                    assert!(session.finish_query(&query, Some(result), due).unwrap());
                }
            }
        }
        match action[1].as_str().unwrap() {
            "type" => {
                let transaction = state
                    .replace_selection(action[2].as_str().unwrap())
                    .unwrap()
                    .with_user_event("input.type");
                state.update(transaction.clone()).unwrap();
                session
                    .update_after_apply(&state, &transaction, &transaction, now)
                    .unwrap();
            }
            "start" => assert!(session.start_completion(now)),
            "sources" => session.set_sources(source_ids(action[2].as_str().unwrap()), now),
            "empty" => assert!(
                session
                    .finish_query(&empty_reply.take().unwrap(), None, now)
                    .unwrap()
            ),
            "poll" => (),
            other => panic!("unknown action: {other}"),
        }
        let status = match session.status() {
            CompletionStatus::Inactive => None,
            CompletionStatus::Pending => Some("pending"),
            CompletionStatus::Active => Some("active"),
        };
        let labels: Vec<_> = session
            .options()
            .unwrap()
            .iter()
            .map(|option| &option.item.label)
            .collect();
        assert_eq!(
            json!({"deadline": session.deadline().map(|due| due.as_millis()),
                "status": status, "labels": labels, "calls": calls}),
            *step,
            "{name}: {action}",
        );
    }
}

#[test]
fn unchanged_sources_keep_typing_deadline() {
    replay("same while typing is queued");
}

#[test]
fn unchanged_sources_keep_explicit_deadline() {
    replay("same while explicit start is queued");
}

#[test]
fn unchanged_sources_do_not_wake_a_pending_source() {
    replay("same after a late empty reply");
}

#[test]
fn reordering_sources_rearms_the_deadline_and_changes_call_order() {
    replay("reordered");
}

#[test]
fn replacing_a_source_rearms_the_deadline_and_changes_the_batch() {
    replay("replaced");
}
