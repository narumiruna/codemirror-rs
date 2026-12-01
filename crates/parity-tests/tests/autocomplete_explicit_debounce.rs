//! Replay cancellation of a queued start against the pinned browser fixture.

use std::time::Duration;

use codemirror_rs::{
    EditorSelection, EditorState, Transaction,
    autocomplete::session::{CompletionConfig, CompletionSession, CompletionStatus, SourceId},
};
use serde_json::{Value, json};

fn session(typing_delay: Duration) -> (EditorState, CompletionSession) {
    let mut state = EditorState::new("x ");
    state
        .update(Transaction::default().with_selection(EditorSelection::single(2, 2)))
        .unwrap();
    let session = CompletionSession::new(
        &state,
        CompletionConfig {
            typing_delay,
            ..CompletionConfig::default()
        },
        [SourceId(1)],
    );
    (state, session)
}

fn apply(
    state: &mut EditorState,
    session: &mut CompletionSession,
    transaction: Transaction,
    now: Duration,
) {
    state.update(transaction.clone()).unwrap();
    session
        .update_after_apply(state, &transaction, &transaction, now)
        .unwrap();
}

fn type_text(state: &mut EditorState, session: &mut CompletionSession, text: &str, now: Duration) {
    let transaction = state
        .replace_selection(text)
        .unwrap()
        .with_user_event("input.type");
    apply(state, session, transaction, now);
}

fn replay(name: &str) {
    let case = include_str!("fixtures/autocomplete_explicit_debounce.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|case| case["name"] == name)
        .unwrap();
    let (mut state, mut session) =
        session(Duration::from_millis(case["typingDelay"].as_u64().unwrap()));
    let mut calls = Vec::new();
    for (action, expected) in case["actions"]
        .as_array()
        .unwrap()
        .iter()
        .zip(case["steps"].as_array().unwrap())
    {
        let now = Duration::from_millis(action[0].as_u64().unwrap());
        while let Some(due) = session.deadline().filter(|&due| due <= now) {
            for query in session.take_queries(due) {
                calls.push(json!([
                    due.as_millis(),
                    query.state().text().as_str(),
                    query.position,
                    query.explicit,
                ]));
                assert!(session.finish_query(&query, None, due).unwrap());
            }
        }
        match action[1].as_str().unwrap() {
            "start" => assert!(session.start_completion(now)),
            "close" => assert!(session.close_completion()),
            "move" => apply(
                &mut state,
                &mut session,
                Transaction::default().with_selection(EditorSelection::single(0, 0)),
                now,
            ),
            "type" => type_text(&mut state, &mut session, action[2].as_str().unwrap(), now),
            "poll" => (),
            other => panic!("unknown action: {other}"),
        }
        let status = match session.status() {
            CompletionStatus::Inactive => None,
            CompletionStatus::Pending => Some("pending"),
            CompletionStatus::Active => Some("active"),
        };
        assert_eq!(
            json!({"deadline": session.deadline().map(|due| due.as_millis()), "status": status,
                "calls": calls}),
            *expected,
            "{name}: {action}",
        );
    }
}

#[test]
fn closing_before_the_start_timer_keeps_one_short_delay() {
    replay("close before start timer");
}

#[test]
fn moving_before_the_start_timer_keeps_one_short_delay() {
    replay("move before start timer");
}

#[test]
fn a_fired_start_timer_restores_the_typing_delay() {
    replay("start timer already fired");
}

#[test]
fn closing_an_implicit_request_keeps_the_typing_delay() {
    replay("close an implicit request");
}

#[test]
fn closing_the_host_session_clears_the_short_delay() {
    let typing_delay = Duration::from_millis(117);
    let (mut state, mut session) = session(typing_delay);
    assert!(session.start_completion(Duration::ZERO));
    session.close();
    assert_eq!(session.deadline(), None);
    let now = Duration::from_millis(200);
    type_text(&mut state, &mut session, "f", now);
    assert_eq!(session.deadline(), Some(now + typing_delay));
}
