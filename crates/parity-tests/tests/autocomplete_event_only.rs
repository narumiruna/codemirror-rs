use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    EditorSelection, EditorState, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionQuery, CompletionSession, CompletionStatus,
        SourceId, SourceResult,
    },
};
use serde_json::{Value, json};

const CASES: &str = include_str!("fixtures/autocomplete_event_only.jsonl");

fn read(session: &CompletionSession) -> Value {
    let status = match session.status() {
        CompletionStatus::Inactive => None,
        CompletionStatus::Pending => Some("pending"),
        CompletionStatus::Active => Some("active"),
    };
    let labels: Vec<_> = session
        .options()
        .unwrap()
        .into_iter()
        .map(|row| &row.item.label)
        .collect();
    json!([status, labels])
}

fn call(query: &CompletionQuery) -> Value {
    json!([
        query.state().text().as_str(),
        query.position,
        query.explicit
    ])
}

fn replay(row: &Value) {
    let phase = row["phase"].as_str().unwrap();
    let event = row["event"].as_str().unwrap();
    let case = format!(
        "{phase} {event} activateOnTyping={}",
        row["activateOnTyping"]
    );
    let ms = Duration::from_millis;
    let config = CompletionConfig {
        activate_on_typing: row["activateOnTyping"].as_bool().unwrap(),
        typing_delay: ms(24),
        ..CompletionConfig::default()
    };
    let mut state = EditorState::new("前 a");
    state
        .update(Transaction::default().with_selection(EditorSelection::single(5, 5)))
        .unwrap();
    let mut session = CompletionSession::new(&state, config, [SourceId(1)]);
    let mut calls = Vec::new();
    let validations = Arc::new(Mutex::new(Vec::new()));
    let mut result = SourceResult::new(
        if phase == "at-start" { 5 } else { 4 },
        [CompletionItem::new("alpha")],
    );
    if matches!(phase, "valid" | "running" | "closed-running") {
        let validations = Arc::clone(&validations);
        result = result.with_valid_for(move |text, range, _| {
            validations
                .lock()
                .unwrap()
                .push(json!([text, range.start, range.end]));
            true
        });
    }

    let mut pending = None;
    let now = if phase == "idle" {
        Duration::ZERO
    } else {
        assert!(session.start_completion(Duration::ZERO));
        if phase == "queued" {
            ms(35)
        } else {
            let query = session.take_queries(ms(50)).pop().unwrap();
            calls.push(call(&query));
            if matches!(phase, "running" | "closed-running") {
                pending = Some(query);
            } else {
                assert!(
                    session
                        .finish_query(&query, Some(result.clone()), ms(50))
                        .unwrap()
                );
            }
            if phase == "closed-running" {
                assert!(session.close_completion());
            }
            ms(55)
        }
    };
    assert_eq!(read(&session), row["before"], "before: {case}");
    let tx = Transaction::default().with_user_event(event);
    state.update(tx.clone()).unwrap();
    assert!(!session.update_after_apply(&state, &tx, &tx, now).unwrap());
    assert_eq!(read(&session), row["after"], "after: {case}");
    if let Some(query) = pending {
        assert!(
            session
                .finish_query(&query, Some(result.clone()), now)
                .unwrap()
        );
    }

    let mut serve = |session: &mut CompletionSession, at| {
        for query in session.take_queries(at) {
            calls.push(call(&query));
            assert!(
                session
                    .finish_query(&query, Some(result.clone()), at)
                    .unwrap()
            );
        }
        calls.len()
    };
    let settled = if phase == "queued" {
        assert_eq!(serve(&mut session, ms(49)), 0, "not due yet: {case}");
        assert_eq!(
            json!(serve(&mut session, ms(50))),
            row["callsAtFirstDeadline"],
            "original deadline: {case}"
        );
        ms(85)
    } else {
        now + ms(30)
    };
    serve(&mut session, settled);
    assert_eq!(read(&session), row["settled"], "settled: {case}");
    assert_eq!(json!(calls), row["calls"], "source calls: {case}");
    assert_eq!(
        json!(*validations.lock().unwrap()),
        row["validations"],
        "validation calls: {case}"
    );
    assert_eq!(session.state().text().as_str(), "前 a");
    assert_eq!(session.state().selection().main().range(), 5..5);
}

#[test]
fn event_only_typing_observes_activation_without_rearming_unchanged_requests() {
    for row in CASES
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
    {
        if matches!(
            row["phase"].as_str().unwrap(),
            "idle" | "queued" | "running" | "closed-running"
        ) {
            replay(&row);
        }
    }
}

#[test]
fn event_only_typing_and_backspacing_revalidate_open_results() {
    for row in CASES
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
    {
        if matches!(
            row["phase"].as_str().unwrap(),
            "open" | "valid" | "at-start"
        ) {
            replay(&row);
        }
    }
}
