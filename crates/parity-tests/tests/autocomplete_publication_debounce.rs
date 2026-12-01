use std::time::Duration;

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionQuery, CompletionSession, CompletionStatus,
        SourceId, SourceResult,
    },
};
use serde_json::{Value, json};

const PRIMARY: SourceId = SourceId(1);
const LATE: SourceId = SourceId(2);
const CASES: &str = include_str!("fixtures/autocomplete_publication_debounce.jsonl");

fn type_text(state: &mut EditorState, session: &mut CompletionSession, text: &str, now: Duration) {
    let from = state.selection().main().head();
    let to = from + text.len();
    let tx = Transaction::new(ChangeSet::single(Change::new(from..from, text)).unwrap())
        .with_selection(EditorSelection::single(to, to))
        .with_user_event("input.type");
    state.update(tx.clone()).unwrap();
    session.update_after_apply(state, &tx, &tx, now).unwrap();
}

fn poll(
    session: &mut CompletionSession,
    calls: &mut Vec<Value>,
    now: Duration,
) -> Vec<CompletionQuery> {
    let queries = session.take_queries(now);
    for query in &queries {
        calls.push(json!([
            if query.source() == PRIMARY {
                "primary"
            } else {
                "late"
            },
            now.as_millis(),
            query.state().text().as_str(),
            query.position,
            query.explicit,
        ]));
    }
    queries
}

fn snapshot(session: &CompletionSession, calls: &[Value], now: Duration) -> Value {
    let status = match session.status() {
        CompletionStatus::Inactive => None,
        CompletionStatus::Pending => Some("pending"),
        CompletionStatus::Active => Some("active"),
    };
    let labels: Vec<_> = session
        .options()
        .unwrap()
        .iter()
        .map(|row| &row.item.label)
        .collect();
    json!({
        "at": now.as_millis(),
        "deadline": session.deadline().map(|due| due.as_millis()),
        "status": status,
        "labels": labels,
        "calls": calls,
    })
}

fn replay(name: &str) {
    let expected = CASES
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == name)
        .unwrap();
    let time = |value: &Value| Duration::from_millis(value.as_u64().unwrap());
    let typing_delay = time(&expected["typingDelay"]);
    let update_sync_time = time(&expected["syncTime"]);
    let mut state = EditorState::new("é ");
    state
        .update(Transaction::default().with_selection(EditorSelection::single(3, 3)))
        .unwrap();
    let config = CompletionConfig {
        typing_delay,
        update_sync_time,
        ..CompletionConfig::default()
    };
    let mut session = CompletionSession::new(&state, config, [PRIMARY, LATE]);
    let mut calls = Vec::new();
    let result = |label, valid| {
        SourceResult::new(3, [CompletionItem::new(label)])
            .with_valid_for_regex(valid)
            .unwrap()
    };

    type_text(&mut state, &mut session, "f", Duration::ZERO);
    let [primary, late] = poll(&mut session, &mut calls, typing_delay)
        .try_into()
        .unwrap();
    let first = (name != "retry-without-popup").then(|| result("fox", "f"));
    assert!(session.finish_query(&primary, first, typing_delay).unwrap());
    assert!(poll(&mut session, &mut calls, typing_delay + update_sync_time).is_empty());

    let before_reply = time(&expected["beforeReply"]["at"]);
    if name == "explicit-disabled" {
        assert!(session.start_completion(before_reply));
    } else {
        type_text(&mut state, &mut session, "o", before_reply);
    }
    assert_eq!(
        snapshot(&session, &calls, before_reply),
        expected["beforeReply"],
        "before reply: {name}"
    );

    let after_reply = time(&expected["afterReply"]["at"]);
    let reply = match name {
        "empty-disabled" => None,
        "result" => Some(result("fold", "fo")),
        _ => Some(result("fold", "f")),
    };
    assert!(session.finish_query(&late, reply, after_reply).unwrap());
    // Poll any immediate retry separately from the shared debounce.
    poll(&mut session, &mut calls, after_reply);
    assert_eq!(
        snapshot(&session, &calls, after_reply),
        expected["afterReply"],
        "after reply: {name}"
    );

    poll(
        &mut session,
        &mut calls,
        time(&expected["beforeReply"]["deadline"]),
    );
    assert_eq!(
        json!(calls),
        expected["atOriginalDeadline"],
        "original deadline: {name}"
    );
    poll(
        &mut session,
        &mut calls,
        time(&expected["afterReply"]["deadline"]),
    );
    assert_eq!(json!(calls), expected["finalCalls"], "final calls: {name}");
}

#[test]
fn publishing_a_result_rearms_the_pending_typing_debounce() {
    replay("result");
}

#[test]
fn publishing_an_empty_reply_rearms_the_typing_debounce_for_a_disabled_popup() {
    replay("empty-disabled");
}

#[test]
fn refreshing_a_disabled_popup_rearms_the_typing_debounce_without_delaying_a_retry() {
    replay("retry-disabled");
}

#[test]
fn refreshing_a_disabled_popup_rearms_the_explicit_debounce_without_delaying_a_retry() {
    replay("explicit-disabled");
}

#[test]
fn retry_without_a_publication_keeps_the_other_providers_deadline() {
    replay("retry-without-popup");
}
