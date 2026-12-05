use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditError,
    utf16::{
        EditorSelection, EditorState, StateEffect, StateEffectType, Text, TextInput,
        TransactionChanges, TransactionSpec,
        collab::{
            AuthorityUpdate, CollabConfig, ReplicaError, Update, UpdateDescription, collab,
            collab_state, rebase_pinned_updates, receive_pinned_updates, receive_updates,
        },
    },
};
use serde_json::{Value, json};

#[test]
fn stateful_mappers_follow_pinned_order_even_when_the_receipt_is_rejected() {
    let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
    let mark = StateEffectType::with_mapping({
        let calls = calls.clone();
        move |value: &String, changes| {
            let ranges: Vec<_> = changes
                .changed_ranges()
                .map(|(a, b)| [a.start, a.end, b.start, b.end])
                .collect();
            let mut calls = calls.lock().unwrap();
            calls.push(json!([
                value,
                changes.length(),
                changes.new_length(),
                ranges
            ]));
            (value != "drop").then(|| format!("{value}:{}", calls.len()))
        }
    });
    let take_calls = || std::mem::take(&mut *calls.lock().unwrap());
    let marks = |effects: &[StateEffect]| -> Vec<String> {
        effects
            .iter()
            .map(|e| e.get(&mark).unwrap().clone())
            .collect()
    };
    let show = |updates: &[Update]| -> Vec<Value> {
        updates.iter().map(|update| {
            json!({"client": update.client_id(), "wire": update.changes().to_json(), "marks": marks(update.effects())})
        }).collect()
    };
    for line in include_str!("fixtures/collab_unit_stateful_mapper.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let label = row["name"].as_str().unwrap();
        let original = Text::from_json(row["original"].as_str().unwrap()).unwrap();
        let mut state = EditorState::new_with_extensions(
            TextInput::Text(&original),
            EditorSelection::single(0, 0),
            collab(
                CollabConfig::new("me", 7)
                    .with_shared_effects(|update| Ok(update.transaction().effects.clone())),
            ),
        )
        .unwrap();
        let decode = |key: &str| -> Vec<Update> {
            row[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| {
                    Update::from_changes_json(
                        value["client"].as_str().unwrap(),
                        value["wire"].as_str().unwrap(),
                    )
                    .unwrap()
                    .with_effects(
                        value["marks"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|v| mark.of(v.as_str().unwrap().to_owned())),
                    )
                })
                .collect()
        };
        for update in decode("local") {
            state = state
                .resolve_transaction(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(update.changes())),
                    effects: update.effects(),
                    ..TransactionSpec::default()
                }])
                .unwrap()
                .apply(&state)
                .unwrap()
                .state;
        }
        assert!(take_calls().is_empty());
        let history = decode("history");
        let before = collab_state(&state).unwrap().unwrap();
        let pending = before.sendable_updates();
        if label != "checked geometry" {
            assert!(matches!(
                receive_updates(&state, 7, &history),
                Err(ReplicaError::Edit(EditError::MismatchedLength))
            ));
            assert!(take_calls().is_empty(), "checked API preflight");
        }
        let plan = receive_pinned_updates(&state, 7, &history);
        if let Some(rejected) = row.get("rejected") {
            assert!(matches!(
                plan,
                Err(ReplicaError::Edit(EditError::MismatchedLength))
            ));
            assert_eq!(&json!(take_calls()), rejected, "{label}");
            assert!(Arc::ptr_eq(
                &before,
                &collab_state(&state).unwrap().unwrap()
            ));
            continue;
        }
        let plan = plan.unwrap();
        let wire = plan.changes.to_json();
        let txn = plan.apply(&state).unwrap();
        let next = collab_state(&txn.state).unwrap().unwrap();
        let remaining = next.sendable_updates();
        assert_eq!(remaining.len(), 2);
        for (mapped, old) in remaining.iter().zip(&pending[1..]) {
            assert!(std::ptr::eq(
                mapped.origin_context().unwrap(),
                old.origin_context().unwrap()
            ));
        }
        let authority = history
            .iter()
            .try_fold(original, |text, update| update.changes().apply(&text))
            .ok();
        assert_eq!(next.synced_text(), authority.as_ref());
        assert_eq!(
            json!({"changes": wire, "marks": marks(&txn.effects), "doc": next.text().to_json(),
            "version": next.synced_version(), "queue": show(remaining), "calls": take_calls()}),
            row["receipt"],
            "{label}"
        );
        for rebase in row["rebases"].as_array().unwrap() {
            let over: Vec<_> = history
                .iter()
                .enumerate()
                .map(|(index, update)| {
                    if rebase["described"]
                        .as_array()
                        .unwrap()
                        .contains(&json!(index))
                    {
                        AuthorityUpdate::Description(UpdateDescription {
                            client_id: update.client_id().unwrap(),
                            changes: update.changes().desc(),
                        })
                    } else {
                        AuthorityUpdate::Full(update)
                    }
                })
                .collect();
            let rebased = rebase_pinned_updates(pending, &over).unwrap();
            assert!(
                rebased
                    .iter()
                    .all(|update| update.origin_context().is_none())
            );
            assert_eq!(json!(show(&rebased)), rebase["queue"], "{label}");
            assert_eq!(json!(take_calls()), rebase["calls"], "{label}");
        }
    }
}
