use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditError,
    utf16::{
        EditorSelection, EditorState, StateEffect, StateEffectType, TextInput, TransactionChanges,
        TransactionPlan, TransactionSpec,
        collab::{
            AuthorityError, AuthorityUpdate, CollabConfig, EffectMapping, ReplicaError,
            SharedEffectType, Update, UpdateDescription, collab, collab_state,
            rebase_pinned_updates, rebase_updates_mixed, receive_pinned_updates, receive_updates,
        },
    },
};
use serde_json::{Value, json};

fn array(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn record(calls: &Mutex<Vec<Value>>, value: &str, mapping: EffectMapping<'_>) -> Option<String> {
    let desc = mapping.desc();
    let ranges: Vec<_> = desc
        .changed_ranges()
        .map(|(a, b)| [a.start, a.end, b.start, b.end])
        .collect();
    let inserts = match mapping {
        EffectMapping::Full(changes) => Some(
            changes
                .iter_changes(true)
                .map(|(_, _, text)| text.to_lines())
                .collect::<Vec<_>>(),
        ),
        EffectMapping::Description(_) => None,
    };
    let mut calls = calls.lock().unwrap();
    calls.push(json!([
        value,
        desc.length(),
        desc.new_length(),
        ranges,
        inserts
    ]));
    (value != "drop").then(|| format!("{value}:{}", calls.len()))
}

fn describe_calls(calls: &Value) -> Value {
    let mut calls = calls.clone();
    for call in calls.as_array_mut().unwrap() {
        call[4] = Value::Null;
    }
    calls
}

#[test]
fn shared_effects_see_the_mapping_representation_used_by_pinned_collab() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let full = SharedEffectType::with_mapping({
        let calls = calls.clone();
        move |value: &String, mapping| record(&calls, value, mapping)
    });
    let legacy = StateEffectType::with_mapping({
        let calls = calls.clone();
        move |value: &String, desc| record(&calls, value, EffectMapping::Description(desc))
    });
    let take_calls = || std::mem::take(&mut *calls.lock().unwrap());
    let decode = |entries: &Value| {
        array(entries)
            .iter()
            .map(|entry| {
                Update::from_changes_json(string(&entry[0]), string(&entry[1]))
                    .unwrap()
                    .with_effects(array(entry)[2..].iter().map(|value| {
                        let value = string(value).to_owned();
                        if value.starts_with("legacy") {
                            legacy.of(value)
                        } else {
                            full.of(value)
                        }
                    }))
            })
            .collect::<Vec<_>>()
    };
    let marks = |effects: &[StateEffect]| -> Vec<String> {
        effects
            .iter()
            .map(|effect| {
                full.get(effect)
                    .or_else(|| effect.get(&legacy))
                    .unwrap()
                    .clone()
            })
            .collect()
    };
    let show = |updates: &[Update]| -> Vec<Vec<String>> {
        updates
            .iter()
            .map(|update| {
                [
                    update.client_id().unwrap().to_owned(),
                    update.changes().to_json(),
                ]
                .into_iter()
                .chain(marks(update.effects()))
                .collect()
            })
            .collect()
    };
    for line in include_str!("fixtures/collab_unit_effect_payload.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = string(&row["name"]);
        let checked_error = row["checkedError"].as_str();
        let mut state = EditorState::new_with_extensions(
            TextInput::Units(&[97, 98, 99, 100]),
            EditorSelection::single(0, 0),
            collab(
                CollabConfig::new("me", 7)
                    .with_shared_effects(|update| Ok(update.transaction().effects.clone())),
            ),
        )
        .unwrap();
        for update in decode(&row["local"]) {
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
        let history = decode(&row["history"]);
        let replica = collab_state(&state).unwrap().unwrap();
        let pending = replica.sendable_updates();
        let full_history: Vec<_> = history.iter().map(AuthorityUpdate::Full).collect();
        let checked = receive_updates(&state, 7, &history);
        let expected = &row["receipt"];
        let verify_receipt = |plan: TransactionPlan, calls: Value| {
            assert_eq!(json!(take_calls()), calls, "{name}");
            assert_eq!(
                plan.changes.to_json(),
                string(&expected["changes"]),
                "{name}"
            );
            let txn = plan.apply(&state).unwrap();
            assert!(take_calls().is_empty(), "applying the prepared receipt");
            assert_eq!(json!(marks(&txn.effects)), expected["marks"], "{name}");
            let next = collab_state(&txn.state).unwrap().unwrap();
            assert_eq!(
                json!(show(next.sendable_updates())),
                expected["queue"],
                "{name}"
            );
        };
        match checked_error {
            Some("echo") => {
                assert_eq!(
                    checked.unwrap_err(),
                    ReplicaError::MismatchedAcknowledgement
                );
                assert_eq!(
                    rebase_updates_mixed(pending, &full_history).unwrap_err(),
                    AuthorityError::MismatchedAcknowledgement
                );
                assert!(take_calls().is_empty(), "checked echo preflight");
            }
            Some("length") => {
                assert_eq!(
                    checked.unwrap_err(),
                    ReplicaError::Edit(EditError::MismatchedLength)
                );
                assert!(take_calls().is_empty(), "{name}: checked receipt preflight");
                assert_eq!(
                    receive_pinned_updates(&state, 7, &history).unwrap_err(),
                    ReplicaError::Edit(EditError::MismatchedLength),
                    "{name}"
                );
                assert_eq!(
                    json!(take_calls()),
                    row["rejected"],
                    "{name}: rejection trace"
                );
                assert!(Arc::ptr_eq(
                    &replica,
                    &collab_state(&state).unwrap().unwrap()
                ));
                if row["rejectedRebase"] == true {
                    assert_eq!(
                        rebase_pinned_updates(pending, &full_history).unwrap_err(),
                        AuthorityError::Edit(EditError::MismatchedLength)
                    );
                    assert!(take_calls().is_empty(), "{name}: pinned rebase preflight");
                }
                continue;
            }
            None => verify_receipt(checked.unwrap(), describe_calls(&expected["calls"])),
            _ => unreachable!(),
        }
        verify_receipt(
            receive_pinned_updates(&state, 7, &history).unwrap(),
            expected["calls"].clone(),
        );
        for rebase in array(&row["rebases"]) {
            let over: Vec<_> = history
                .iter()
                .enumerate()
                .map(|(index, update)| {
                    if array(&rebase["described"]).contains(&json!(index)) {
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
            assert_eq!(json!(show(&rebased)), rebase["queue"], "{name}");
            assert_eq!(json!(take_calls()), rebase["calls"], "{name}");
            if checked_error.is_none() {
                let checked = rebase_updates_mixed(pending, &over).unwrap();
                assert_eq!(json!(show(&checked)), rebase["queue"], "{name}");
                assert_eq!(
                    json!(take_calls()),
                    describe_calls(&rebase["calls"]),
                    "{name}"
                );
            }
        }
    }
}
