use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, MapMode, Transaction as ByteTransaction,
    utf16::{
        ChangePermission, ChangeSet, EditorSelection, EditorState, History, StateConfig,
        StateEffect, StateEffectType, StateField, Text, TextInput, TransactionChanges,
        TransactionExtension, TransactionFilterResult, TransactionPlan, TransactionSpec,
        collab::{
            Authority, AuthorityError, AuthorityUpdate, Collab, Replica, ReplicaError, Update,
            UpdateDescription, rebase_updates, rebase_updates_described, rebase_updates_mixed,
        },
    },
};
use serde_json::{Value, json};

type Point = (String, usize);

#[derive(Clone)]
struct Trace {
    calls: Arc<Mutex<Vec<Value>>>,
    point: StateEffectType<Point>,
}

impl Trace {
    fn new() -> Self {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let sink = calls.clone();
        let point = StateEffectType::with_mapping(move |(name, at): &Point, desc| {
            let after = desc.map_pos(*at, Assoc::Before, MapMode::TrackDel);
            sink.lock().unwrap().push(json!([
                "map",
                name,
                at,
                desc.length(),
                desc.new_length(),
                after
            ]));
            after.map(|at| (name.clone(), at))
        });
        Self { calls, point }
    }

    fn points(&self, effects: &[StateEffect]) -> Vec<Point> {
        effects
            .iter()
            .filter_map(|effect| effect.get(&self.point).cloned())
            .collect()
    }

    fn updates(&self, updates: &[Update]) -> Vec<Value> {
        updates.iter().map(|update| json!({
            "id": update.client_id(), "changes": update.changes().to_json(), "points": self.points(update.effects()),
            "origin": update.origin().map(|plan| {
                let time = *plan.annotation(ByteTransaction::time_annotation()).unwrap();
                let stamp = if time >= 1000 { json!("default") } else { json!(time) };
                json!([plan.changes.to_json(), stamp])
            }),
        })).collect()
    }

    fn push(&self, row: Value) {
        self.calls.lock().unwrap().push(row);
    }
}

struct Peer {
    collab: Collab,
    history: History,
    latest: StateField<Vec<Point>>,
}

impl Peer {
    fn new(
        id: &str,
        version: usize,
        doc: &Text,
        selection: EditorSelection,
        trace: &Trace,
    ) -> Self {
        let field_trace = trace.clone();
        let latest = StateField::new(
            |_| Ok(Vec::new()),
            move |_, update| Ok(field_trace.points(&update.transaction().effects)),
        );
        let reader = latest.reader();
        let share = trace.clone();
        let (change_id, filter_id, extend_id, share_id) =
            (id.to_owned(), id.to_owned(), id.to_owned(), id.to_owned());
        let collab = Collab::with_shared_effects(id, version, move |update| {
            let plan = update.transaction();
            let field = update
                .state()
                .field(&reader)?
                .ok_or(ConfigurationError::MissingField)?;
            share.push(json!([
                "share",
                share_id,
                plan.changes.to_json(),
                update.start().text().to_json(),
                update.state().text().to_json(),
                &*field
            ]));
            Ok(plan
                .effects
                .iter()
                .filter(|effect| {
                    effect
                        .get(&share.point)
                        .is_some_and(|(name, _)| name.starts_with("share-"))
                })
                .cloned()
                .collect())
        });
        let (change, filter, extend) = (trace.clone(), trace.clone(), trace.clone());
        let config = StateConfig::new(&[], true)
            .with_change_filter(move |_, plan| {
                change.push(json!(["change", change_id, plan.changes.to_json()]));
                ChangePermission::Allow
            })
            .with_transaction_filter(move |_, plan| {
                filter.push(json!(["filter", filter_id, plan.changes.to_json()]));
                Ok(TransactionFilterResult::Transaction(plan))
            })
            .with_transaction_extender(move |_, plan| {
                extend.push(json!([
                    "extend",
                    extend_id,
                    plan.changes.to_json(),
                    plan.annotation(ByteTransaction::remote_annotation()) == Some(&true)
                ]));
                TransactionExtension::default()
            });
        let state = EditorState::new_with_config(
            TextInput::Text(doc),
            selection,
            collab.install(config).with_field(&latest),
        )
        .unwrap();
        Self {
            collab,
            history: History::new(state),
            latest,
        }
    }

    fn state(&self) -> &EditorState {
        self.history.state()
    }

    fn replica(&self) -> Arc<Replica> {
        self.collab.state(self.state()).unwrap().unwrap()
    }
}

fn changes(wire: &str) -> ChangeSet {
    ChangeSet::from_json(wire).unwrap()
}

fn describe(update: &Update) -> UpdateDescription<'_> {
    UpdateDescription {
        client_id: update.client_id().unwrap(),
        changes: update.changes().desc(),
    }
}

#[test]
fn installed_collaboration_matches_pinned_state_and_effects() {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/collab_unit_effects.jsonl")).unwrap();
    let doc = Text::from_json(row["doc"].as_str().unwrap()).unwrap();
    let selection = EditorSelection::from_json(row["initial"].as_str().unwrap()).unwrap();
    let version = serde_json::from_value(row["version"].clone()).unwrap();
    let trace = Trace::new();
    let mut peers: Vec<_> = row["peers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| {
            Peer::new(
                id.as_str().unwrap(),
                version,
                &doc,
                selection.clone(),
                &trace,
            )
        })
        .collect();
    let mut authority = Authority::new(version, doc);
    for (index, step) in row["steps"].as_array().unwrap().iter().enumerate() {
        let action = &step["action"];
        let id = action["id"].as_str().unwrap();
        let label = format!("step {index}: {id} {}", action["op"]);
        let peer = peers
            .iter_mut()
            .find(|peer| peer.replica().client_id() == Some(id))
            .unwrap();
        let previous = peer.replica();
        let version = previous.synced_version();
        let (update, accepted) = match action["op"].as_str().unwrap() {
            "local" => {
                let selection =
                    serde_json::from_value::<Option<[usize; 2]>>(action["selection"].clone())
                        .unwrap()
                        .map(|[a, b]| EditorSelection::single(a, b));
                let changes = changes(step["updateWire"].as_str().unwrap());
                let effects: Vec<_> =
                    serde_json::from_value::<Vec<Point>>(action["points"].clone())
                        .unwrap()
                        .into_iter()
                        .map(|point| trace.point.of(point))
                        .collect();
                let annotations =
                    [ByteTransaction::time_annotation().of(action["time"].as_u64().unwrap())];
                let update = peer
                    .history
                    .dispatch(&[TransactionSpec {
                        changes: Some(TransactionChanges::Prepared(&changes)),
                        selection: selection.as_ref(),
                        effects: &effects,
                        annotations: &annotations,
                        ..TransactionSpec::default()
                    }])
                    .unwrap();
                (Some(update), Value::Null)
            }
            "submit" => {
                let (_, updates) = authority
                    .accept_updates(version, previous.sendable_updates())
                    .unwrap_or_else(|error| panic!("{label}: {error:?}"));
                (None, json!(trace.updates(updates)))
            }
            "receive" => {
                let updates = authority.updates_since(version).unwrap();
                let plan = peer
                    .collab
                    .receive_updates(peer.state(), version, updates)
                    .unwrap_or_else(|error| panic!("{label}: {error:?}"));
                (
                    Some(peer.history.apply_resolved(plan).unwrap()),
                    Value::Null,
                )
            }
            "rebase" => {
                let suffix = authority.updates_since(version).unwrap();
                let pending = previous.sendable_updates();
                let mapped = match action["mode"].as_str().unwrap() {
                    "full" => rebase_updates(pending, suffix),
                    "described" => {
                        let descriptions: Vec<_> = suffix.iter().map(describe).collect();
                        rebase_updates_described(pending, &descriptions)
                    }
                    "mixed" => {
                        let mixed: Vec<_> = suffix
                            .iter()
                            .enumerate()
                            .map(|(index, update)| {
                                if index % 2 == 0 {
                                    AuthorityUpdate::Description(describe(update))
                                } else {
                                    AuthorityUpdate::Full(update)
                                }
                            })
                            .collect();
                        rebase_updates_mixed(pending, &mixed)
                    }
                    _ => unreachable!(),
                }
                .unwrap_or_else(|error| panic!("{label}: {error:?}"));
                (None, json!(trace.updates(&mapped)))
            }
            "undo" => (peer.history.undo_transaction().unwrap(), Value::Null),
            _ => unreachable!(),
        };
        assert_eq!(accepted, step["accepted"], "{label}: accepted");
        let tr = update.map(|update| {
            let changes = update.changes.to_json();
            let applied = update.transaction;
            json!({"changes": changes, "effects": trace.points(&applied.effects),
                "remote": applied.annotation(ByteTransaction::remote_annotation()), "add": applied.annotation(ByteTransaction::add_to_history_annotation())})
        });
        assert_eq!(json!(tr), step["transaction"], "{label}: transaction");
        if action["op"] == "local" && action["time"] == 130 {
            assert!(
                Arc::ptr_eq(&previous, &peer.replica()),
                "an idle queue retains its identity"
            );
        }
        let snapshots: Vec<_> = peers
            .iter()
            .map(|peer| {
                let replica = peer.replica();
                json!([
                    replica.client_id(),
                    replica.synced_version(),
                    peer.state().text().to_json(),
                    peer.state().selection().to_json(),
                    &*peer.state().field(&peer.latest).unwrap().unwrap(),
                    trace.updates(replica.sendable_updates()),
                    [peer.history.undo_depth(), peer.history.redo_depth()]
                ])
            })
            .collect();
        assert_eq!(json!(snapshots), step["snapshots"], "{label}: snapshots");
        assert_eq!(
            authority.text().to_json(),
            step["authority"],
            "{label}: authority"
        );
        let calls = std::mem::take(&mut *trace.calls.lock().unwrap());
        assert_eq!(json!(calls), step["calls"], "{label}: callback order");
    }
}

#[test]
fn bad_late_updates_do_not_run_earlier_effect_mappers() {
    let calls = Arc::new(AtomicUsize::new(0));
    let sink = calls.clone();
    let mark = StateEffectType::with_mapping(move |_: &(), _| {
        sink.fetch_add(1, Ordering::Relaxed);
        Some(())
    });
    let doc = Text::from_json(r#"["😀"]"#).unwrap();
    let mut replica = Replica::new("a", 3, doc.clone());
    replica
        .apply_local_with_effects(changes(r#"[1,[1,"x"]]"#), vec![mark.of(())])
        .unwrap();
    let peer = Update::new("b", changes("[2]")).with_effects([mark.of(())]);
    let bad_echo = Update::new("a", changes(r#"[1,[1,"y"]]"#));
    assert!(matches!(
        replica.receive_updates_with_effects(3, &[peer.clone(), bad_echo]),
        Err(ReplicaError::MismatchedAcknowledgement)
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(replica.synced_version(), 3);
    assert_eq!(replica.text().to_json(), r#"["\ud83dx"]"#);
    assert_eq!(replica.sendable_updates().len(), 1);

    let mut authority = Authority::new(3, doc);
    authority.accept_updates(3, &[peer]).unwrap();
    let submitted = replica.sendable_updates()[0].clone();
    let wrong_length = Update::new("a", changes("[1]")).with_effects([mark.of(())]);
    assert!(matches!(
        authority.accept_updates(3, &[submitted, wrong_length]),
        Err(AuthorityError::Edit(EditError::MismatchedLength))
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(authority.version(), 4);
}

#[test]
fn peer_receipts_reject_duplicate_bindings_and_masked_history_policy() {
    let collab = Collab::new("a", 0);
    let start = EditorState::new_with_config(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(1, 1),
        collab.install(StateConfig::default()),
    )
    .unwrap();
    let peer = Update::new("b", changes(r#"[1,[0,"Q"]]"#));
    let plan = collab.receive_updates(&start, 0, &[peer]).unwrap();
    let mut duplicate = plan.clone();
    duplicate
        .annotations
        .extend(plan.annotations.iter().cloned());
    let mut masked = plan.clone();
    masked
        .annotations
        .insert(0, ByteTransaction::add_to_history_annotation().of(true));
    for invalid in [duplicate, masked] {
        assert!(matches!(
            invalid.apply(&start),
            Err(EditError::Configuration(
                ConfigurationError::InvalidFieldData
            ))
        ));
        assert_eq!(collab.state(&start).unwrap().unwrap().synced_version(), 0);
    }
    let accepted = plan.apply(&start).unwrap();
    assert_eq!(accepted.state.text().to_json(), r#"["\ud800Q"]"#);
    assert_eq!(
        collab
            .state(&accepted.state)
            .unwrap()
            .unwrap()
            .synced_version(),
        1
    );
}

#[test]
fn a_described_echo_checks_geometry_but_not_unavailable_text() {
    let original = Update::new("a", changes(r#"[1,[1,"\udc00"]]"#));
    let same_geometry = Update::new("a", changes(r#"[1,[1,"Y"]]"#));
    let different_geometry = Update::new("a", changes(r#"[[1,"Y"],1]"#));
    let pending = [original];
    assert_eq!(
        rebase_updates(&pending, std::slice::from_ref(&same_geometry)),
        Err(AuthorityError::MismatchedAcknowledgement)
    );
    assert!(
        rebase_updates_described(&pending, &[describe(&same_geometry)])
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        rebase_updates_described(&pending, &[describe(&different_geometry)]),
        Err(AuthorityError::MismatchedAcknowledgement)
    );
}

#[test]
fn echo_only_hooks_can_replace_a_receipt_but_cannot_reuse_a_stale_binding() {
    let mode = Arc::new(AtomicUsize::new(0));
    let filter_mode = mode.clone();
    let collab = Collab::new("a", 7);
    let config = collab.install(StateConfig::default().with_transaction_filter(
        move |_, mut plan| {
            if plan.changes.is_empty() {
                match filter_mode.load(Ordering::Relaxed) {
                    1 => plan = TransactionPlan::new(changes(r#"[[1,"z"],1]"#)),
                    2 => plan.changes = changes(r#"[[1,"z"],1]"#),
                    _ => {}
                }
            }
            Ok(TransactionFilterResult::Transaction(plan))
        },
    ));
    let start = EditorState::new_with_config(
        TextInput::Units(&[0xd800, 0xdc00]),
        EditorSelection::single(1, 1),
        config,
    )
    .unwrap();
    let state = start
        .update(&changes(r#"[1,[1,"x"]]"#), None)
        .unwrap()
        .state;
    let echo = [Update::new("a", changes(r#"[1,[1,"x"]]"#))];
    mode.store(1, Ordering::Relaxed);
    let replaced_plan = collab.receive_updates(&state, 7, &echo).unwrap();
    let replaced = replaced_plan.apply(&state).unwrap().state;
    let queue = collab.state(&replaced).unwrap().unwrap();
    assert_eq!(queue.synced_version(), 7);
    assert_eq!(queue.sendable_updates().len(), 2);
    assert_eq!(queue.text().to_json(), r#"["zx"]"#);
    mode.store(2, Ordering::Relaxed);
    assert!(matches!(
        collab.receive_updates(&state, 7, &echo),
        Err(ReplicaError::StateMismatch)
    ));
    mode.store(0, Ordering::Relaxed);
    let stale = collab.receive_updates(&state, 7, &echo).unwrap();
    let newer = state
        .update(&changes(r#"[1,[1,"x"]]"#), None)
        .unwrap()
        .state;
    assert_eq!(newer.text(), state.text());
    assert!(matches!(
        stale.apply(&newer),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    ));
    assert_eq!(
        collab
            .state(&newer)
            .unwrap()
            .unwrap()
            .sendable_updates()
            .len(),
        2
    );
}
