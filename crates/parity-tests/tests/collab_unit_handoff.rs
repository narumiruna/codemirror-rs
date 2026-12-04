use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, MapMode, Precedence, Transaction as ByteTransaction,
    utf16::{
        ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateEffectType, Text,
        TextInput, TransactionChanges, TransactionSpec,
        collab::{
            CollabConfig, ReplicaError, Update, collab, collab_state, get_client_id,
            get_synced_version, receive_updates, sendable_updates,
        },
    },
};
use serde_json::{Value, json};

fn rows(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/collab_unit_handoff.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

type Point = (String, usize);

#[test]
fn keeps_start_policy_and_maps_the_handoff_like_pinned_collab() {
    let time = ByteTransaction::time_annotation();
    let effect = StateEffectType::with_mapping(|(name, position): &Point, changes| {
        changes
            .map_pos(*position, Assoc::After, MapMode::Simple)
            .map(|at| (name.clone(), at))
    });
    let calls = Arc::new(Mutex::new(Vec::new()));
    let policy = |id: &str, version| {
        let id = id.to_owned();
        let key = effect.clone();
        let sink = calls.clone();
        collab(
            CollabConfig::new(id.clone(), version).with_shared_effects(move |update| {
                let transaction = update.transaction();
                let cycle = ReplicaError::Edit(EditError::Configuration(
                    ConfigurationError::DependencyCycle,
                ));
                assert_eq!(get_synced_version(*update.state()), Err(cycle));
                assert_eq!(sendable_updates(*update.state()), Err(cycle));
                let before = update.start().context();
                let pending = sendable_updates(before).unwrap();
                sink.lock().unwrap().push(json!([
                    id,
                    transaction.annotation(time),
                    get_client_id(before)?,
                    get_client_id(*update.state())?,
                    get_synced_version(before).unwrap(),
                    pending.iter().map(Update::client_id).collect::<Vec<_>>()
                ]));
                Ok(transaction
                    .effects
                    .iter()
                    .filter(|effect| effect.get(&key).is_some_and(|point| point.0 == id))
                    .cloned()
                    .collect())
            }),
        )
    };
    let slot = Compartment::new();
    let text = Text::from_json(r#"["x😀","\ud800!"]"#).unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(2, 2),
        slot.of(policy("old", 7)),
    )
    .unwrap();
    let mut retained = BTreeMap::<u64, Update>::new();
    for row in rows("step") {
        let action = &row["action"];
        let marks = |input: &Value| {
            serde_json::from_value::<Vec<Point>>(input.clone())
                .unwrap()
                .into_iter()
                .map(|point| effect.of(point))
                .collect::<Vec<_>>()
        };
        let plan = if let Some(batch) = action["batch"].as_array() {
            let start = collab_state(&state).unwrap().unwrap();
            let updates = batch
                .iter()
                .map(|entry| {
                    Update::from_changes_json(
                        entry[0].as_str().unwrap(),
                        entry[1].as_str().unwrap(),
                    )
                    .unwrap()
                    .with_effects(marks(&entry[2]))
                })
                .collect::<Vec<_>>();
            receive_updates(&state, start.synced_version(), &updates).unwrap()
        } else {
            let mut effects = marks(&action["marks"]);
            if let Some(client) = action["client"].as_str() {
                effects.push(
                    slot.reconfigure(policy(client, action["version"].as_u64().unwrap() as usize)),
                );
            }
            let changes = action["edit"]
                .as_str()
                .map(|json| ChangeSet::from_json(json).unwrap());
            state
                .resolve_transaction(&[TransactionSpec {
                    changes: changes.as_ref().map(TransactionChanges::Prepared),
                    annotations: &[time.of(action["time"].as_u64().unwrap())],
                    effects: &effects,
                    ..TransactionSpec::default()
                }])
                .unwrap()
        };
        let tx = plan.apply(&state).unwrap();
        let replica = collab_state(&tx.state).unwrap().unwrap();
        let stamped: Vec<_> = replica.sendable_updates().iter().map(|pending| {
            let origin = pending.origin_context().unwrap();
            let stamp = *origin.transaction().annotation(time).unwrap();
            if let Some(previous) = retained.insert(stamp, pending.clone()) {
                assert!(std::ptr::eq(previous.origin_context().unwrap(), origin));
            }
            let markers: Vec<_> = pending.effects().iter().filter_map(|value| value.get(&effect)).collect();
            json!({"client": pending.client_id(), "changes": pending.changes().to_json(), "stamp": stamp, "marks": markers})
        }).collect();
        let observed: Vec<_> = tx
            .effects
            .iter()
            .filter_map(|value| value.get(&effect))
            .collect();
        let remote = tx.annotation(ByteTransaction::remote_annotation()) == Some(&true);
        assert_eq!(
            json!({"kind": "step", "action": action, "client": replica.client_id(), "version": replica.synced_version(),
            "queue": stamped, "doc": replica.text().to_json(), "authority": replica.synced_text().unwrap().to_json(),
            "head": tx.state.selection().main().head(), "effects": observed, "events": std::mem::take(&mut *calls.lock().unwrap()), "remote": remote}),
            row
        );
        state = tx.state;
    }
    let end = collab_state(&state).unwrap().unwrap();
    assert!(end.sendable_updates().is_empty());
    for old_id in ["old", "new"] {
        let unexpected = Update::new(
            old_id,
            ChangeSet::of(end.synced_text().unwrap().len(), []).unwrap(),
        );
        assert!(matches!(
            receive_updates(&state, end.synced_version(), &[unexpected]),
            Err(ReplicaError::UnexpectedAcknowledgement)
        ));
    }
    drop(state);
    for row in rows("origin") {
        let stamp = row["stamp"].as_u64().unwrap();
        let origin = retained[&stamp].origin_context().unwrap();
        let start = origin.start_revision().unwrap();
        let result = origin.revision().unwrap();
        let queue = |revision: &codemirror_rs::utf16::collab::ReplicaRevision| {
            revision
                .sendable_updates()
                .iter()
                .map(|update| update.client_id().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            json!({"kind": "origin", "stamp": stamp, "startId": start.client_id(), "resultId": result.client_id(),
            "startQueue": queue(start), "resultQueue": queue(result)}),
            row
        );
    }
}

#[test]
fn same_transaction_installation_uses_the_previous_absent_policy() {
    let row = rows("attachment").next().unwrap();
    let marker = StateEffectType::new();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let attach = collab(CollabConfig::new("attached", 18).with_shared_effects({
        let calls = calls.clone();
        let marker = marker.clone();
        move |_| {
            calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(vec![marker.of(())])
        }
    }));
    let start = EditorState::new_with_config(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(1, 1),
        Default::default(),
    )
    .unwrap();
    let edit = ChangeSet::from_json(r#"[1,[0,"\udfff"]]"#).unwrap();
    let attached = start
        .resolve_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&edit)),
            effects: &[attach.append(), marker.of(())],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&start)
        .unwrap()
        .state;
    let first = collab_state(&attached).unwrap().unwrap();
    let origin = first.sendable_updates()[0].origin_context().unwrap();
    assert!(origin.start_revision().is_none());
    let configure = |state: &EditorState, effect| {
        state
            .resolve_transaction(&[TransactionSpec {
                effects: &[effect],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply(state)
            .unwrap()
            .state
    };
    let removed = configure(&attached, Extension::default().reconfigure());
    assert!(collab_state(&removed).unwrap().is_none());
    assert_eq!(get_client_id(removed.context()).unwrap(), "");
    assert_eq!(
        get_synced_version(removed.context()),
        Err(ReplicaError::NotConfigured)
    );
    assert_eq!(
        sendable_updates(removed.context()),
        Err(ReplicaError::NotConfigured)
    );
    assert!(matches!(
        receive_updates(&removed, 18, &[]),
        Err(ReplicaError::NotConfigured)
    ));
    let fresh = collab_state(&configure(
        &removed,
        collab(CollabConfig::new("fresh", 22)).append(),
    ))
    .unwrap()
    .unwrap();
    assert_eq!(
        json!({"kind": "attachment", "id": first.client_id(), "owner": first.sendable_updates()[0].client_id(),
        "marks": first.sendable_updates()[0].effects().len(), "sharedCalls": calls.load(std::sync::atomic::Ordering::Relaxed),
        "synced": first.synced_version(), "doc": first.text().to_json(), "freshId": fresh.client_id(),
        "freshVersion": fresh.synced_version(), "freshPending": fresh.sendable_updates().len()}),
        row
    );
}

#[test]
fn a_prepared_receipt_cannot_cross_an_id_handoff() {
    let slot = Compartment::new();
    let start = EditorState::new_with_extensions(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(0, 0),
        slot.of(collab(CollabConfig::new("old", 3))),
    )
    .unwrap();
    let queued = start
        .update(&ChangeSet::from_json(r#"[1,[0,"!"]]"#).unwrap(), None)
        .unwrap()
        .state;
    let before = collab_state(&queued).unwrap().unwrap();
    let stale = receive_updates(&queued, 3, before.sendable_updates()).unwrap();
    let handoff = queued
        .resolve_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(collab(CollabConfig::new("new", 22)))],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&queued)
        .unwrap()
        .state;
    assert!(matches!(
        stale.apply(&handoff),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    ));
    let after = collab_state(&handoff).unwrap().unwrap();
    assert_eq!(after.client_id(), Some("new"));
    assert_eq!(after.synced_version(), 3);
    assert_eq!(after.sendable_updates()[0].client_id(), Some("old"));
}

#[test]
fn partially_specified_configurations_merge_and_generated_ids_are_stable() {
    let row = rows("config").next().unwrap();
    let state = |extension| {
        EditorState::new_with_extensions(
            TextInput::Units(&[]),
            EditorSelection::single(0, 0),
            extension,
        )
    };
    let policy = CollabConfig::default().with_shared_effects(|_| Ok(vec![]));
    let mut explicit = policy.clone();
    explicit.client_id = Some(String::new());
    let merged = state(Extension::group([
        collab(policy.with_start_version(0)),
        collab(explicit),
    ]))
    .unwrap();
    assert!(matches!(
        state(Extension::group([
            collab(CollabConfig::default().with_start_version(0)),
            collab(CollabConfig::default().with_start_version(1))
        ])),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    ));
    let generated = collab(CollabConfig::default().with_start_version(42));
    let first = collab_state(&state(generated.clone()).unwrap())
        .unwrap()
        .unwrap();
    let second = collab_state(&state(generated).unwrap()).unwrap().unwrap();
    let merged = collab_state(&merged).unwrap().unwrap();
    let id = first.client_id().unwrap();
    assert_eq!(Some(id), second.client_id());
    let in_range = (1..=6).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte.is_ascii_lowercase())
        && u32::from_str_radix(id, 36).is_ok_and(|value| value < 1_000_000_000);
    assert_eq!(
        json!({"kind": "config", "emptyId": merged.client_id(), "zeroVersion": merged.synced_version(),
        "version": first.synced_version(), "generatedRange": in_range}),
        row
    );
}

#[test]
fn configuration_precedence_and_appends_preserve_the_existing_queue() {
    let first = collab(CollabConfig::default().with_start_version(5));
    let second = collab(CollabConfig::default());
    let initial = |extension| {
        EditorState::new_with_extensions(
            TextInput::Units(&[b'a'.into()]),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap()
    };
    let ids = [&first, &second]
        .map(|extension| get_client_id(initial(extension.clone()).context()).unwrap());
    let mut state = initial(first.clone())
        .update(&ChangeSet::from_json(r#"[1,[0,"!"]]"#).unwrap(), None)
        .unwrap()
        .state;
    let initial_queue = collab_state(&state)
        .unwrap()
        .unwrap()
        .sendable_update_snapshot();
    // The native generator is random. A collision does not distinguish order.
    let label = |id: &str| ids.iter().position(|known| known == id).unwrap();
    for row in rows("extension-order") {
        let effect = match row["name"].as_str().unwrap() {
            "append" => second.clone().append(),
            "prepend by precedence" => second.clone().with_precedence(Precedence::Highest).append(),
            "replace in reverse order" => {
                Extension::group([second.clone(), first.clone()]).reconfigure()
            }
            "replace and discard appends" => first.clone().reconfigure(),
            name => panic!("unexpected step: {name}"),
        };
        state = state
            .resolve_transaction(&[TransactionSpec {
                effects: &[effect],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply(&state)
            .unwrap()
            .state;
        let replica = collab_state(&state).unwrap().unwrap();
        let queue = replica.sendable_update_snapshot();
        let expected_id = row["id"].as_u64().unwrap() as usize;
        assert_eq!(
            replica.client_id(),
            Some(ids[expected_id].as_str()),
            "{}",
            row["name"]
        );
        assert_eq!(json!(replica.synced_version()), row["version"]);
        assert_eq!(json!(label(queue[0].client_id().unwrap())), row["owner"]);
        assert_eq!(json!(Arc::ptr_eq(&queue, &initial_queue)), row["same"]);
    }
}
