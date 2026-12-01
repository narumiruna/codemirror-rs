use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, SelectionRange, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionSession, CompletionStatus, SourceId,
        SourceResult,
    },
    commands::delete_char_backward,
};
use serde_json::{Value, json};

fn observe(session: &CompletionSession) -> Value {
    let status = match session.status() {
        CompletionStatus::Inactive => None,
        CompletionStatus::Pending => Some("pending"),
        CompletionStatus::Active => Some("active"),
    };
    let rows: Vec<_> = session
        .options()
        .unwrap()
        .into_iter()
        .map(|row| &row.item.label)
        .collect();
    json!([status, rows])
}

fn replay(retains_popup: bool) {
    for line in include_str!("fixtures/autocomplete_backspace_limit.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if (row["after"][0] == "active") != retains_popup {
            continue;
        }
        let name = row["name"].as_str().unwrap();
        let cursors: Vec<usize> = serde_json::from_value(row["cursors"].clone()).unwrap();
        let mut state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            ALLOW_MULTIPLE_SELECTIONS.of(true),
        )
        .unwrap();
        let selection = EditorSelection::new(
            cursors
                .iter()
                .map(|&pos| SelectionRange::new(pos, pos))
                .collect(),
            cursors.len() - 1,
        )
        .unwrap();
        state
            .update(Transaction::default().with_selection(selection))
            .unwrap();
        let mut session =
            CompletionSession::new(&state, CompletionConfig::default(), [SourceId(1)]);
        let explicit = row["explicit"].as_bool().unwrap();
        session.start(explicit, Duration::ZERO);
        let now = Duration::from_millis(100);
        let query = session.take_queries(now).pop().unwrap();
        assert_eq!(query.explicit, explicit, "{name}");
        let calls = Arc::new(Mutex::new(Vec::new()));
        let record = calls.clone();
        let result = SourceResult::new(
            serde_json::from_value(row["from"].clone()).unwrap(),
            [CompletionItem::new(row["label"].as_str().unwrap())],
        )
        .with_valid_for(move |text, range, _| {
            record
                .lock()
                .unwrap()
                .push(json!([text, range.start, range.end]));
            true
        });
        assert!(
            session.finish_query(&query, Some(result), now).unwrap(),
            "{name}"
        );
        assert_eq!(observe(&session), row["before"], "{name}");

        let transaction = delete_char_backward(&state).unwrap().unwrap();
        let changes = transaction.changes().desc(state.text().len()).unwrap();
        state.update(transaction.clone()).unwrap();
        session
            .update(
                &state,
                &changes,
                transaction.selection().is_some(),
                transaction.user_event(),
                now,
            )
            .unwrap();
        let cursors: Vec<_> = state
            .selection()
            .ranges()
            .iter()
            .map(|range| range.head())
            .collect();
        assert_eq!(json!(state.text().as_str()), row["doc"], "{name}");
        assert_eq!(json!(cursors), row["afterCursors"], "{name}");
        assert_eq!(observe(&session), row["after"], "{name}");
        assert_eq!(json!(*calls.lock().unwrap()), row["validations"], "{name}");
    }
}

#[test]
fn backspace_keeps_completion_at_its_editor_limit() {
    replay(true);
}

#[test]
fn backspace_dismisses_completion_below_its_editor_limit() {
    replay(false);
}
