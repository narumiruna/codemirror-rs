use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_rs::{
    Assoc, EditError, MapMode, Transaction as ByteTransaction,
    utf16::{
        ChangeSet, EditorSelection, EditorState, StateEffect, StateEffectType, Text, TextInput,
        TransactionChanges, TransactionSpec,
        collab::{
            AuthorityError, AuthorityUpdate, CollabConfig, Replica, ReplicaError, Update,
            UpdateDescription, collab, collab_state, rebase_pinned_updates, rebase_updates_mixed,
            receive_pinned_updates, receive_updates,
        },
    },
};
use serde_json::{Value, json};

fn editor(text: &Text, head: usize, client: &str) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(head, head),
        collab(
            CollabConfig::new(client, 7)
                .with_shared_effects(|update| Ok(update.transaction().effects.clone())),
        ),
    )
    .unwrap()
}

fn marks(effects: &[StateEffect], marker: &StateEffectType<Value>) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| effect.get(marker).cloned())
        .collect()
}

fn decode(value: &Value, marker: &StateEffectType<Value>) -> Update {
    let client = value["client"].as_str().unwrap_or("me");
    let change = match value["changes"].as_str() {
        Some(wire) => ChangeSet::from_json(wire),
        None => ChangeSet::from_json(&value["changes"].to_string()),
    }
    .unwrap();
    Update::new(client, change).with_effects(
        value["marks"]
            .as_array()
            .unwrap()
            .iter()
            .cloned()
            .map(|value| marker.of(value)),
    )
}

fn wire_value(update: &Update, marker: &StateEffectType<Value>, exact: bool) -> Value {
    let changes = update.changes().to_json();
    let changes = if exact {
        json!(changes)
    } else {
        serde_json::from_str(&changes).unwrap()
    };
    json!({"client": update.client_id(), "changes": changes, "marks": marks(update.effects(), marker)})
}

fn local_edit(state: &EditorState, update: &Update) -> EditorState {
    state
        .resolve_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(update.changes())),
            effects: update.effects(),
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(state)
        .unwrap()
        .state
}

#[test]
fn pinned_queue_head_matching_and_peer_classification_are_opt_in() {
    let marker = StateEffectType::new();
    for line in include_str!("fixtures/collab_unit_pinned_echo.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let original = Text::from_json(row["original"].as_str().unwrap()).unwrap();
        let mut state = editor(&original, 2, "me");
        if let Some(edit) = row["local"].as_str() {
            state = local_edit(
                &state,
                &Update::from_changes_json("me", edit)
                    .unwrap()
                    .with_effects([marker.of(json!("local"))]),
            );
        }
        let echo = decode(&row["echo"], &marker);
        let updates = std::slice::from_ref(&echo);
        let replica = collab_state(&state).unwrap().unwrap();
        let expected_error = if replica.sendable_updates().is_empty() {
            ReplicaError::UnexpectedAcknowledgement
        } else {
            ReplicaError::MismatchedAcknowledgement
        };
        assert!(
            matches!(receive_updates(&state, 7, updates), Err(error) if error == expected_error)
        );
        let over = [AuthorityUpdate::Full(&echo)];
        let rebased = rebase_pinned_updates(replica.sendable_updates(), &over).unwrap();
        assert_eq!(
            json!(
                rebased
                    .iter()
                    .map(|update| wire_value(update, &marker, true))
                    .collect::<Vec<_>>()
            ),
            row["rebased"]
        );
        if !replica.sendable_updates().is_empty() {
            assert_eq!(
                rebase_updates_mixed(replica.sendable_updates(), &over),
                Err(AuthorityError::MismatchedAcknowledgement)
            );
        }
        let plan = receive_pinned_updates(&state, 7, updates).unwrap();
        let changes = plan.changes.to_json();
        let tx = plan.apply(&state).unwrap();
        let next = collab_state(&tx.state).unwrap().unwrap();
        let actual = json!({"doc": next.text().to_json(), "confirmed": next.synced_text().to_json(), "head": tx.state.selection().main().head(),
            "version": next.synced_version(), "queue": next.sendable_updates().iter().map(|u| wire_value(u, &marker, true)).collect::<Vec<_>>(),
            "changes": changes, "marks": marks(&tx.effects, &marker), "remote": tx.annotation(ByteTransaction::remote_annotation()),
            "history": tx.annotation(ByteTransaction::add_to_history_annotation())});
        assert_eq!(actual, row["frame"], "{}", row["name"]);
    }
}

#[test]
fn full_and_described_split_echo_histories_follow_pinned_batch_results() {
    let row: Value = serde_json::from_str(
        include_str!("fixtures/collab_split_wire_oracle.jsonl")
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let marker = StateEffectType::new();
    let source: Vec<_> = row["source"].as_str().unwrap().encode_utf16().collect();
    let text = Text::from_lines(&[&source]).unwrap();
    let start = editor(&text, 0, "a");
    let state = row["local"]
        .as_array()
        .unwrap()
        .iter()
        .fold(start, |state, update| {
            local_edit(&state, &decode(update, &marker))
        });
    let prefix: Vec<_> = row["prefix"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| decode(item, &marker))
        .collect();
    let pending = collab_state(&state).unwrap().unwrap();
    let earlier = receive_pinned_updates(&state, 7, &prefix)
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    for label in ["concrete", "described"] {
        let over: Vec<_> = prefix
            .iter()
            .map(|update| {
                if label == "described" {
                    AuthorityUpdate::Description(UpdateDescription {
                        client_id: update.client_id(),
                        changes: update.changes().desc(),
                    })
                } else {
                    AuthorityUpdate::Full(update)
                }
            })
            .collect();
        let rebased = rebase_pinned_updates(pending.sendable_updates(), &over).unwrap();
        assert_eq!(rebased.len(), 1);
        assert_eq!(wire_value(&rebased[0], &marker, false), row[label]["echo"]);
        assert!(rebased[0].origin().is_none());
        let all = [prefix.as_slice(), rebased.as_slice()].concat();
        for (input, version, batch, name) in [
            (&state, 7, all.as_slice(), "sameBatch"),
            (
                &earlier,
                7 + prefix.len(),
                rebased.as_slice(),
                "afterPrefix",
            ),
        ] {
            let next = receive_pinned_updates(input, version, batch)
                .unwrap()
                .apply(input)
                .unwrap()
                .state;
            let snapshot = collab_state(&next).unwrap().unwrap();
            let doc = String::from_utf16(&snapshot.text().to_units()).unwrap();
            let confirmed = String::from_utf16(&snapshot.synced_text().to_units()).unwrap();
            let queue = snapshot
                .sendable_updates()
                .iter()
                .map(|u| wire_value(u, &marker, false))
                .collect::<Vec<_>>();
            assert_eq!(
                json!({"doc": doc, "queue": queue, "version": snapshot.synced_version()}),
                row[label][name]
            );
            assert_eq!(json!(confirmed), row[label]["authority"]);
            if label == "concrete" {
                assert!(matches!(
                    receive_updates(input, version, batch),
                    Err(ReplicaError::MismatchedAcknowledgement)
                ));
            }
        }
    }
}

#[test]
fn pinned_rebase_uses_mixed_history_and_retains_unmapped_origins() {
    let marker = StateEffectType::with_mapping(|value: &Value, changes| {
        changes
            .map_pos(value.as_u64()? as usize, Assoc::After, MapMode::TrackDel)
            .map(|at| json!(at))
    });
    for line in include_str!("fixtures/collab_mixed_history.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = &row["name"];
        let source: Vec<_> = row["source"].as_str().unwrap().encode_utf16().collect();
        let mut authority = Text::from_lines(&[&source]).unwrap();
        let state = row["local"].as_array().unwrap().iter().fold(
            editor(&authority, 0, "a"),
            |state, input| {
                let update = Update::from_changes_json("a", &input["changes"].to_string())
                    .unwrap()
                    .with_effects(input["at"].as_u64().map(|at| marker.of(json!(at))));
                local_edit(&state, &update)
            },
        );
        let pending = collab_state(&state).unwrap().unwrap();
        let history = row["history"].as_array().unwrap();
        let wire: Vec<_> = history
            .iter()
            .map(|entry| {
                let update = Update::from_changes_json(
                    entry["client"].as_str().unwrap(),
                    &entry["changes"].to_string(),
                )
                .unwrap();
                authority = update.changes().apply(&authority).unwrap();
                update
            })
            .collect();
        assert_eq!(
            json!(String::from_utf16(&authority.to_units()).unwrap()),
            row["authority"],
            "{name}"
        );
        let over: Vec<_> = wire
            .iter()
            .zip(history)
            .map(|(update, spec)| {
                if spec["described"] == true {
                    AuthorityUpdate::Description(UpdateDescription {
                        client_id: update.client_id(),
                        changes: update.changes().desc(),
                    })
                } else {
                    AuthorityUpdate::Full(update)
                }
            })
            .collect();
        let rebased = rebase_pinned_updates(pending.sendable_updates(), &over).unwrap();
        let output: Vec<_> = rebased
            .iter()
            .map(|update| {
                authority = update.changes().apply(&authority).unwrap();
                if let Some(origin) = update.origin_context() {
                    assert!(pending.sendable_updates().iter().any(|entry| {
                        entry
                            .origin_context()
                            .is_some_and(|prior| std::ptr::eq(prior, origin))
                    }));
                }
                let mut item = wire_value(update, &marker, false);
                // The shared byte-coordinate fixture reports each mapped mark
                // as the UTF-8 width of the optimistic prefix, not as units.
                let mark_bytes: Vec<_> = marks(update.effects(), &marker)
                    .iter()
                    .map(|value| {
                        let at = value.as_u64().unwrap() as usize;
                        let units = authority.slice_units(0..at, &[10]).unwrap();
                        String::from_utf16_lossy(&units).len()
                    })
                    .collect();
                item["marks"] = json!(mark_bytes);
                item["origin"] = json!(update.origin().is_some());
                item
            })
            .collect();
        assert_eq!(json!(output), row["pending"], "{name}");
        assert_eq!(
            json!(String::from_utf16(&authority.to_units()).unwrap()),
            row["optimistic"],
            "{name}"
        );
    }
}

#[test]
fn pinned_matching_still_validates_version_and_geometry_before_mapping_effects() {
    let count = Arc::new(AtomicUsize::new(0));
    let marker = StateEffectType::with_mapping({
        let count = count.clone();
        move |_: &(), _| {
            count.fetch_add(1, Ordering::Relaxed);
            Some(())
        }
    });
    let text = Text::from_lines(&[&[0xd800]]).unwrap();
    let mut session = Replica::new("a", 7, text.clone());
    let first = Update::new("b", ChangeSet::of(1, []).unwrap()).with_effects([marker.of(())]);
    let invalid = Update::new("c", ChangeSet::of(5, []).unwrap());
    assert!(matches!(
        session.receive_pinned_updates(6, std::slice::from_ref(&first)),
        Err(ReplicaError::UnexpectedVersion { .. })
    ));
    assert!(matches!(
        session.receive_pinned_updates(7, &[first, invalid]),
        Err(ReplicaError::Edit(EditError::MismatchedLength))
    ));
    assert_eq!(session.synced_version(), 7);
    assert_eq!(session.text(), &text);
    assert!(session.sendable_updates().is_empty());
    assert_eq!(count.load(Ordering::Relaxed), 0);
}
