use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use codemirror_rs::{
    Assoc, EditError, MapMode, Transaction as ByteTransaction,
    utf16::{
        CandidateFilterResult, ChangeSet, EditorSelection, EditorState, Extension, History,
        StateConfig, StateEffect, StateEffectType, Text, TextInput, Transaction,
        TransactionChanges, TransactionFilterResult, TransactionSpec,
        collab::{
            AuthorityError, AuthorityUpdate, CollabConfig, Replica, ReplicaError, Update,
            UpdateDescription, collab, collab_state, prepare_pinned_updates, rebase_pinned_updates,
            rebase_updates_mixed, receive_pinned_updates, receive_updates,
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

#[test]
fn sendable_update_snapshots_retain_the_queue_under_pinned_conditions() {
    let text = Text::from_json(r#"["A😀Z"]"#).unwrap();
    let mut state = editor(&text, 0, "me");
    for record in include_str!("fixtures/collab_unit_queue_identity.jsonl").lines() {
        let row: Value = serde_json::from_str(record).unwrap();
        let name = row["name"].as_str().unwrap();
        let before = collab_state(&state).unwrap().unwrap();
        let pending = before.sendable_update_snapshot();
        let receive = |updates: &[Update]| {
            receive_pinned_updates(&state, before.synced_version(), updates)
                .unwrap()
                .apply(&state)
                .unwrap()
                .state
        };
        state = match name {
            "selection" => {
                state
                    .update(
                        &ChangeSet::of(4, []).unwrap(),
                        Some(EditorSelection::single(2, 2)),
                    )
                    .unwrap()
                    .state
            }
            "peer edit with empty queue" => {
                receive(&[Update::from_changes_json("peer", r#"[4,[0,"!"]]"#).unwrap()])
            }
            "peer identity edit with pending local" => {
                receive(&[Update::from_changes_json("peer", "[5]").unwrap()])
            }
            "local edit" => local_edit(
                &state,
                &Update::from_changes_json("me", r#"[1,[1,"X"],3]"#).unwrap(),
            ),
            "second local edit" => local_edit(
                &state,
                &Update::from_changes_json("me", r#"[2,[1,"Y"],2]"#).unwrap(),
            ),
            "prefix echo" => receive(&pending[..1]),
            "final echo" => receive(&pending),
            "empty receipt with empty queue"
            | "empty receipt with pending local"
            | "empty receipt after final echo" => receive(&[]),
            _ => panic!("unexpected scenario {name}"),
        };
        let after = collab_state(&state).unwrap().unwrap();
        let result = after.sendable_update_snapshot();
        assert_eq!(json!(Arc::ptr_eq(&result, &pending)), row["same"], "{name}");
        assert_eq!(
            json!(Arc::ptr_eq(&result, &after.sendable_update_snapshot())),
            row["repeated"],
            "{name}"
        );
        assert_eq!(json!(after.synced_version()), row["version"], "{name}");
        let wire = result
            .iter()
            .map(|update| serde_json::from_str::<Value>(&update.changes().to_json()).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(json!(wire), row["wire"], "{name}");
    }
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
        let invalid_base = echo.changes().length() != original.len();
        let expected_error = if invalid_base {
            ReplicaError::Edit(EditError::MismatchedLength)
        } else if replica.sendable_updates().is_empty() {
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
            let expected = if invalid_base {
                AuthorityError::Edit(EditError::MismatchedLength)
            } else {
                AuthorityError::MismatchedAcknowledgement
            };
            assert_eq!(
                rebase_updates_mixed(replica.sendable_updates(), &over),
                Err(expected)
            );
        }
        let frame = |tx: &Transaction, changes| {
            let next = collab_state(&tx.state).unwrap().unwrap();
            json!({"doc": next.text().to_json(), "confirmed": next.synced_text().map(Text::to_json), "head": tx.state.selection().main().head(),
                "version": next.synced_version(), "queue": next.sendable_updates().iter().map(|u| wire_value(u, &marker, true)).collect::<Vec<_>>(),
                "changes": changes, "marks": marks(&tx.effects, &marker), "remote": tx.annotation(ByteTransaction::remote_annotation()),
                "history": tx.annotation(ByteTransaction::add_to_history_annotation())})
        };
        let plan = receive_pinned_updates(&state, 7, updates).unwrap();
        let changes = plan.changes.to_json();
        let tx = plan.apply(&state).unwrap();
        assert_eq!(frame(&tx, changes), row["frame"], "{}", row["name"]);
        for identity in row["identityBatches"].as_array().into_iter().flatten() {
            let clean = editor(&original, 2, "me");
            let batch = identity["history"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| decode(entry, &marker))
                .collect::<Vec<_>>();
            assert!(matches!(
                receive_updates(&clean, 7, &batch),
                Err(ReplicaError::Edit(EditError::MismatchedLength))
            ));
            let plan = receive_pinned_updates(&clean, 7, &batch).unwrap();
            let changes = plan.changes.to_json();
            let next = plan.apply(&clean).unwrap();
            assert_eq!(frame(&next, changes), identity["frame"]);
        }
        if let Some(follow_up) = row.get("followUp") {
            let peer = decode(&follow_up["peer"], &marker);
            let batch = std::slice::from_ref(&peer);
            assert!(matches!(
                receive_updates(&tx.state, 8, batch),
                Err(ReplicaError::UnknownSyncedText)
            ));
            let plan = receive_pinned_updates(&tx.state, 8, batch).unwrap();
            let changes = plan.changes.to_json();
            let next = plan.apply(&tx.state).unwrap();
            assert_eq!(frame(&next, changes), follow_up["frame"]);

            // Origin snapshots report the availability at their own revisions.
            let before = replica.sendable_updates()[0].origin_context().unwrap();
            assert_eq!(before.revision().unwrap().synced_text(), Some(&original));
            let local = Update::new("me", ChangeSet::of(next.state.text().len(), []).unwrap())
                .with_effects([marker.of(json!("local"))]);
            let edited = local_edit(&next.state, &local);
            let after = collab_state(&edited).unwrap().unwrap();
            let origin = after.sendable_updates()[0].origin_context().unwrap();
            assert_eq!(origin.start_revision().unwrap().synced_text(), None);
            assert_eq!(origin.revision().unwrap().synced_text(), None);
        }
    }
}

#[test]
fn pinned_authority_rebase_skips_echo_geometry_and_maps_the_remaining_submission() {
    let marker = StateEffectType::new();
    let variants = include_str!("fixtures/collab_unit_pinned_echo.jsonl")
        .lines()
        .map(|record| serde_json::from_str::<Value>(record).unwrap())
        .find_map(|row| row.get("rebases").and_then(Value::as_array).cloned())
        .unwrap();
    for row in variants {
        let updates = |key: &str| {
            row[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| decode(entry, &marker))
                .collect::<Vec<_>>()
        };
        let submission = updates("submission");
        let history = updates("history");
        let over = history
            .iter()
            .map(|entry| {
                if row["describe"] == true {
                    AuthorityUpdate::Description(UpdateDescription {
                        client_id: entry.client_id().unwrap(),
                        changes: entry.changes().desc(),
                    })
                } else {
                    AuthorityUpdate::Full(entry)
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rebase_updates_mixed(&submission, &over),
            Err(AuthorityError::Edit(EditError::MismatchedLength))
        );
        let rebased = rebase_pinned_updates(&submission, &over).unwrap();
        let actual = rebased
            .iter()
            .map(|update| wire_value(update, &marker, true))
            .collect::<Vec<_>>();
        assert_eq!(json!(actual), row["rebased"], "{row}");
    }
}

#[test]
fn pinned_echo_only_filters_can_keep_the_receipt_and_replace_the_edit() {
    let marker = StateEffectType::new();
    for line in include_str!("fixtures/collab_unit_pinned_filter.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = &row["name"];
        let original = Text::from_json(row["original"].as_str().unwrap()).unwrap();
        let replacement = ChangeSet::from_json(row["replacement"].as_str().unwrap()).unwrap();
        let keep = row["keep"].as_bool().unwrap();
        let shares = Arc::new(AtomicUsize::new(0));
        let preview = Arc::new(Mutex::new(None));
        let read_result = Arc::new(AtomicBool::new(false));
        let filter = StateConfig::default()
            .with_candidate_filter({
                let preview = preview.clone();
                let read_result = read_result.clone();
                move |candidate| {
                    if read_result.load(Ordering::Relaxed) {
                        let replica = collab_state(candidate.state()?)?.unwrap();
                        let origin = replica.sendable_updates().last().unwrap().origin_context().unwrap();
                        let history = origin.revision();
                        let before = json!({
                            "start": origin.start_state().map(|state| state.text().to_json()),
                            "result": origin.state().map(|state| state.text().to_json()),
                            "version": history.map(|history| history.synced_version()),
                            "includesSelf": history.is_some_and(|history| {
                                history.sendable_updates().iter().any(|entry| {
                                    entry.origin_context().is_some_and(|entry| std::ptr::eq(entry, origin))
                                })
                            }),
                        });
                        *preview.lock().unwrap() = Some((replica, before));
                    }
                    Ok(CandidateFilterResult::Keep)
                }
            })
            .with_transaction_filter({
                let replacement = replacement.clone();
                let marker = marker.clone();
                move |_, mut plan| {
                    if plan.changes.is_empty() {
                        plan.changes = replacement.clone();
                        plan.selection = Some(EditorSelection::single(1, 1));
                        plan.effects = vec![marker.of(json!("filter"))];
                        if !keep {
                            plan.annotations.clear();
                        }
                    }
                    Ok(TransactionFilterResult::Transaction(plan))
                }
            });
        let mut state = EditorState::new_with_extensions(
            TextInput::Text(&original),
            EditorSelection::single(0, 0),
            Extension::group([
                collab(CollabConfig::new("me", 7).with_shared_effects({
                    let shares = shares.clone();
                    move |update| {
                        shares.fetch_add(1, Ordering::Relaxed);
                        Ok(update.transaction().effects.clone())
                    }
                })),
                filter.into(),
            ]),
        )
        .unwrap();
        for update in row["pending"].as_array().unwrap() {
            state = local_edit(&state, &decode(update, &marker));
        }
        shares.store(0, Ordering::Relaxed);
        let before = collab_state(&state).unwrap().unwrap();
        let pending = before.sendable_updates();
        let echoes = &pending[..row["echoCount"].as_u64().unwrap() as usize];
        let frame = |tx: &Transaction, changes: &ChangeSet| {
            let replica = collab_state(&tx.state).unwrap().unwrap();
            json!({"doc": replica.text().to_json(), "head": tx.state.selection().main().head(),
                "changes": changes.to_json(), "version": replica.synced_version(),
                "queue": replica.sendable_updates().iter().map(|update| wire_value(update, &marker, true)).collect::<Vec<_>>(),
                "marks": marks(&tx.effects, &marker), "shares": shares.load(Ordering::Relaxed),
                "remote": tx.annotation(ByteTransaction::remote_annotation()),
                "history": tx.annotation(ByteTransaction::add_to_history_annotation())})
        };
        if keep {
            assert!(matches!(
                receive_updates(&state, 7, echoes),
                Err(ReplicaError::StateMismatch)
            ));
        }
        let plan = receive_pinned_updates(&state, 7, echoes).unwrap();
        if keep {
            let mut tampered = plan.clone();
            tampered.changes = ChangeSet::of(state.text().len(), []).unwrap();
            assert!(matches!(
                tampered.apply(&state),
                Err(EditError::Configuration(_))
            ));
        }
        read_result.store(true, Ordering::Relaxed);
        let mut history = History::new(state.clone());
        let prepared = prepare_pinned_updates(&state, 7, echoes).unwrap();
        let received = history.apply_prepared(prepared).unwrap();
        let tx = received.transaction;
        assert_eq!(frame(&tx, &received.changes), row["result"], "{name}");
        assert!(tx.state.same_snapshot(history.state()));
        let next = collab_state(&tx.state).unwrap().unwrap();
        let (preview, preview_origin) = preview.lock().unwrap().take().unwrap();
        assert_eq!(json!(Arc::ptr_eq(&preview, &next)), row["previewSame"]);
        assert_eq!(preview_origin, row["previewOrigin"], "{name}");
        assert_eq!(next.text(), tx.state.text(), "{name}");
        let second = &next.sendable_updates()[usize::from(!keep || echoes.is_empty())];
        assert!(std::ptr::eq(
            second.origin_context().unwrap(),
            pending[1].origin_context().unwrap()
        ));
        if keep {
            let confirmed = echoes.iter().fold(original, |text, update| {
                update.changes().apply(&text).unwrap()
            });
            assert_eq!(next.synced_text(), Some(&confirmed), "{name}");
            let peer = decode(&row["peer"], &marker);
            let plan = receive_pinned_updates(
                &tx.state,
                next.synced_version(),
                std::slice::from_ref(&peer),
            )
            .unwrap();
            let changes = plan.changes.clone();
            let after = plan.apply(&tx.state).unwrap();
            assert_eq!(frame(&after, &changes), row["afterPeer"], "{name}");
            assert_eq!(
                collab_state(&after.state).unwrap().unwrap().synced_text(),
                Some(&peer.changes().apply(&confirmed).unwrap())
            );
        }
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
                        client_id: update.client_id().unwrap(),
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
            let confirmed =
                String::from_utf16(&snapshot.synced_text().unwrap().to_units()).unwrap();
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
                        client_id: update.client_id().unwrap(),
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
fn pinned_receipt_checks_versions_before_mapping_but_does_not_publish_invalid_geometry() {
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
    let batch = [first, invalid];
    let pending = session.sendable_update_snapshot();
    assert!(matches!(
        session.receive_pinned_updates(6, &batch),
        Err(ReplicaError::UnexpectedVersion { .. })
    ));
    let mut at_limit = Replica::new("a", usize::MAX, text.clone());
    assert!(matches!(
        at_limit.receive_pinned_updates(usize::MAX, &batch),
        Err(ReplicaError::VersionOverflow)
    ));
    assert_eq!(count.load(Ordering::Relaxed), 0);

    assert!(matches!(
        session.receive_pinned_updates(7, &batch),
        Err(ReplicaError::Edit(EditError::MismatchedLength))
    ));
    assert_eq!(count.load(Ordering::Relaxed), 1);
    assert_eq!(session.synced_version(), 7);
    assert_eq!(session.synced_text(), Some(&text));
    assert_eq!(session.text(), &text);
    assert!(Arc::ptr_eq(&pending, &session.sendable_update_snapshot()));
}
