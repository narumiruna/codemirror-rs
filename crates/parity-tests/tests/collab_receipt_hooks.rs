use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering::Relaxed},
};
use std::time::UNIX_EPOCH;

use codemirror_rs::{
    Change, ChangePermission, ChangeSet, ConfigurationError, EditError, EditorSelection,
    EditorState, Extension, History, StateEffectType, StateField, Text, Transaction,
    TransactionExtension, change_filter,
    collab::{
        Collab, CollabConfig, CollabError, Update, collab, get_synced_version, receive_updates,
        sendable_updates,
    },
    transaction_extender, transaction_filter,
};
use serde_json::{Value, json};

fn change(range: std::ops::Range<usize>, insert: &str) -> ChangeSet {
    ChangeSet::single(Change::new(range, insert)).unwrap()
}

fn epoch_milliseconds() -> u64 {
    UNIX_EPOCH
        .elapsed()
        .unwrap()
        .as_millis()
        .try_into()
        .unwrap()
}

#[test]
fn standalone_receipts_run_the_pinned_hooks_with_a_timestamp() {
    replay_receipts(true);
}

#[test]
fn installed_receipts_run_the_pinned_hooks_with_a_timestamp() {
    replay_receipts(false);
}

fn replay_receipts(standalone: bool) {
    const SOURCE: &str = "é🦊a";
    const LOCAL_TIME: u64 = 19;
    let source = Text::new(SOURCE);
    let hooks = Arc::new(Mutex::new([(); 4].map(|()| Vec::new())));
    let mark = StateEffectType::<&str>::new();
    let seen = StateField::new(|_| Ok((Value::Null, None)), {
        let mark = mark.clone();
        move |_, update| {
            let tr = update.transaction();
            let marks: Vec<_> = tr
                .effects()
                .iter()
                .filter_map(|eff| eff.get(&mark))
                .collect();
            Ok((
                json!([[tr.is_remote(), tr.add_to_history()], marks]),
                tr.time(),
            ))
        }
    });
    let share = {
        let (hooks, mark) = (hooks.clone(), mark.clone());
        move |tr: &Transaction| {
            hooks.lock().unwrap()[3].push(tr.time());
            tr.effects()
                .iter()
                .filter(|eff| eff.get(&mark).is_some())
                .cloned()
                .collect()
        }
    };
    let mut state = EditorState::with_extensions(
        SOURCE,
        Extension::group([
            if standalone {
                Extension::default()
            } else {
                collab(CollabConfig::new("a", 7).with_shared_effects(share.clone()))
            },
            seen.extension(),
            change_filter({
                let hooks = hooks.clone();
                move |_, tr| {
                    hooks.lock().unwrap()[0].push(tr.time());
                    ChangePermission::Allow
                }
            }),
            transaction_filter({
                let hooks = hooks.clone();
                move |_, tr| {
                    hooks.lock().unwrap()[1].push(tr.time());
                    Ok(tr)
                }
            }),
            transaction_extender({
                let (hooks, mark) = (hooks.clone(), mark.clone());
                move |_, tr| {
                    hooks.lock().unwrap()[2].push(tr.time());
                    let label = if tr.is_remote() {
                        "remote extension"
                    } else {
                        "extension"
                    };
                    TransactionExtension {
                        effects: vec![mark.of(label)],
                        ..Default::default()
                    }
                }
            }),
        ]),
    )
    .unwrap();
    let mut session = standalone.then(|| Collab::new("a", 7, &state).with_shared_effects(share));
    let queue = |state: &EditorState, session: Option<&Collab>| match session {
        Some(session) => session.sendable_updates().to_vec(),
        None => sendable_updates(state).unwrap(),
    };
    let version = |state: &EditorState, session: Option<&Collab>| match session {
        Some(session) => session.synced_version(),
        None => get_synced_version(state).unwrap(),
    };
    for line in include_str!("fixtures/collab_receipt_hooks.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let name = expected["name"].as_str().unwrap();
        let before = epoch_milliseconds();
        let prepared_time = if name == "local" {
            let local = Transaction::new(change(SOURCE.len()..SOURCE.len(), "!"))
                .with_user_event("input")
                .with_time(LOCAL_TIME);
            match &mut session {
                Some(session) => session.apply_local(&mut state, local).unwrap(),
                None => state.update(local).unwrap(),
            }
            None
        } else {
            let updates = match name {
                "acknowledge" => queue(&state, session.as_ref()),
                "effect-only peer" => vec![
                    Update::new("b", ChangeSet::default(), SOURCE.len())
                        .unwrap()
                        .with_effects([mark.of("peer")]),
                ],
                "empty with pending" | "empty without pending" => Vec::new(),
                _ => panic!("unexpected stage: {name}"),
            };
            let from = version(&state, session.as_ref());
            match &mut session {
                Some(session) => {
                    session.receive_updates(&mut state, from, &updates).unwrap();
                    None
                }
                None => {
                    let receipt = receive_updates(&state, from, &updates).unwrap();
                    let time = receipt
                        .time()
                        .expect("prepared receipt must have a timestamp");
                    assert!(
                        (before..=epoch_milliseconds()).contains(&time),
                        "{name}: {time}"
                    );
                    assert!(hooks.lock().unwrap().iter().all(Vec::is_empty));
                    state.update(receipt).unwrap();
                    Some(time)
                }
            }
        };
        let after = epoch_milliseconds();
        let pending: Vec<_> = queue(&state, session.as_ref())
            .iter()
            .map(|update| {
                let marks: Vec<_> = update
                    .effects()
                    .iter()
                    .filter_map(|eff| eff.get(&mark))
                    .collect();
                json!([
                    update.client_id(),
                    update.changes().to_utf16_json(&source).unwrap(),
                    marks,
                    update.origin().unwrap().user_event(),
                    update.origin().unwrap().time()
                ])
            })
            .collect();
        let applied = state.context().field(&seen).unwrap().unwrap();
        let time = applied.1.expect("applied receipt must have a timestamp");
        if name == "local" {
            assert_eq!(time, LOCAL_TIME);
        } else {
            assert!((before..=after).contains(&time), "{name}: {time}");
            if let Some(prepared) = prepared_time {
                assert_eq!(time, prepared, "{name}");
            }
        }
        let hook_times = std::mem::take(&mut *hooks.lock().unwrap());
        assert!(
            hook_times.iter().flatten().all(|at| *at == Some(time)),
            "{name}"
        );
        let calls = hook_times.each_ref().map(Vec::len);
        assert_eq!(
            json!({"name": name, "hooks": calls, "text": state.text().as_str(),
                "seen": applied.0, "timed": applied.1.is_some(),
                "version": version(&state, session.as_ref()), "pending": pending}),
            expected,
            "standalone={standalone}, {name}"
        );
    }
}

#[test]
fn standalone_rejects_edits_added_to_an_acknowledgement_or_empty_batch() {
    for replacement in ["é", "ñ"] {
        let armed = Arc::new(AtomicBool::new(false));
        let mut state = EditorState::with_extensions(
            "éa",
            transaction_filter({
                let armed = armed.clone();
                move |_, tr| {
                    Ok(if armed.load(Relaxed) {
                        tr.with_changes(change(0..2, replacement))
                    } else {
                        tr
                    })
                }
            }),
        )
        .unwrap();
        let mut session = Collab::new("a", 7, &state);
        let selection = EditorSelection::single(4, 4);
        session
            .apply_local(
                &mut state,
                Transaction::new(change(3..3, "!")).with_selection(selection.clone()),
            )
            .unwrap();
        let queue = session.sendable_updates().to_vec();
        armed.store(true, Relaxed);
        for updates in [&[][..], &queue] {
            assert_eq!(
                session.receive_updates(&mut state, 7, updates),
                Err(CollabError::Edit(EditError::Configuration(
                    ConfigurationError::InvalidFieldData
                )))
            );
            assert_eq!(state.text().as_str(), "éa!");
            assert_eq!(state.selection(), &selection);
            assert_eq!(session.synced_version(), 7);
            assert_eq!(session.sendable_updates(), queue);
        }
        armed.store(false, Relaxed);
        session.receive_updates(&mut state, 7, &queue).unwrap();
        assert_eq!(session.synced_version(), 8);
        assert!(session.sendable_updates().is_empty());
    }
}

#[test]
fn a_prepared_remote_receipt_rejects_an_edit_with_the_same_result_but_different_geometry() {
    let mut state = EditorState::with_extensions("aaa", collab(CollabConfig::new("a", 7))).unwrap();
    let selection = EditorSelection::single(2, 2);
    state.set_selection(selection.clone()).unwrap();
    let mut history = History::new(state);
    history
        .update(Transaction::new(change(3..3, "!")), (), |_| (None, ()))
        .unwrap();
    let before = sendable_updates(history.state()).unwrap();
    let remote = Update::new("b", change(0..1, ""), 3).unwrap();
    let receipt = receive_updates(history.state(), 7, &[remote]).unwrap();
    // Deleting a different `a` also produces `aa!`, but maps the cursor differently.
    let altered = receipt.clone().with_changes(change(2..3, ""));
    assert!(matches!(
        history.update(altered, (), |_| (None, ())),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    ));
    assert_eq!(history.state().text().as_str(), "aaa!");
    assert_eq!(history.state().selection(), &selection);
    assert_eq!(history.undo_depth(), 1);
    assert_eq!(get_synced_version(history.state()), Ok(7));
    assert_eq!(sendable_updates(history.state()).unwrap(), before);

    history.update(receipt, (), |_| (None, ())).unwrap();
    assert_eq!(history.state().text().as_str(), "aa!");
    assert_eq!(history.state().selection(), &EditorSelection::single(1, 1));
    assert_eq!(get_synced_version(history.state()), Ok(8));
    assert_eq!(history.undo_depth(), 1);
    assert_eq!(history.undo(), Some(()));
    assert_eq!(history.state().text().as_str(), "aa");
}
