//! Replay user-event annotation handling in @codemirror/state 6.7.6.

use std::sync::{Arc, Mutex};

use codemirror_state::{
    EditorState, Extension, Transaction, TransactionCoordinates, TransactionExtension,
    transaction_extender, transaction_filter,
};
use serde_json::{Value, json};

#[test]
fn empty_spec_events_do_not_shadow_later_event_annotations() {
    replay(|row| row["specs"][0][0] != "annotation");
}

#[test]
fn explicit_empty_events_are_retained_but_do_not_match() {
    replay(|row| row["specs"][0][0] == "annotation");
}

fn replay(include: impl Fn(&Value) -> bool) {
    for line in include_str!("fixtures/transaction_empty_user_event.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if !include(&row) {
            continue;
        }
        let id = row["id"].as_str().unwrap();
        let queries: Arc<[String]> = serde_json::from_value::<Vec<_>>(row["queries"].clone())
            .unwrap()
            .into();
        let hooks = Arc::new(Mutex::new(Vec::new()));
        let mut state = EditorState::with_extensions(
            "🪶\na",
            Extension::group([
                transaction_filter({
                    let (hooks, queries) = (hooks.clone(), queries.clone());
                    move |_, tr| {
                        hooks
                            .lock()
                            .unwrap()
                            .push(json!(["filter", observe(&tr, &queries)]));
                        Ok(tr)
                    }
                }),
                transaction_extender({
                    let (hooks, queries) = (hooks.clone(), queries.clone());
                    move |_, tr| {
                        hooks
                            .lock()
                            .unwrap()
                            .push(json!(["extender", observe(tr, &queries)]));
                        TransactionExtension {
                            annotations: vec![
                                Transaction::user_event_annotation().of("redo".into()),
                            ],
                            ..TransactionExtension::default()
                        }
                    }
                }),
            ]),
        )
        .unwrap();
        let end = state.text().len();
        let changes = Transaction::new(state.changes([(end..end, "!")]).unwrap());
        let specs: Vec<[String; 2]> = serde_json::from_value(row["specs"].clone()).unwrap();
        let metadata = specs.into_iter().map(|[kind, event]| match kind.as_str() {
            "spec" => Transaction::default().with_user_event(event),
            "annotation" => Transaction::default()
                .with_annotation(Transaction::user_event_annotation().of(event)),
            _ => panic!("unknown fixture input: {kind}"),
        });
        let tr = state
            .resolve_transaction_specs(
                std::iter::once(changes)
                    .chain(metadata)
                    .map(|spec| (TransactionCoordinates::Original, spec)),
            )
            .unwrap();
        assert_eq!(state.text().as_str(), "🪶\na", "{id}");
        assert_eq!(json!(*hooks.lock().unwrap()), row["hooks"], "{id}: hooks");
        assert_eq!(observe(&tr, &queries), row["result"], "{id}: result");
        state.apply_resolved(tr).unwrap();
        assert_eq!(state.text().as_str(), "🪶\na!", "{id}");
        assert_eq!(
            hooks.lock().unwrap().len(),
            2,
            "{id}: do not run hooks twice"
        );
    }
}

fn observe(transaction: &Transaction, queries: &[String]) -> Value {
    json!({
        "event": transaction.user_event(),
        "matches": queries.iter().map(|query| transaction.is_user_event(query)).collect::<Vec<_>>(),
    })
}
