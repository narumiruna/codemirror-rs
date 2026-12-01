use std::sync::{
    Arc,
    atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
};

use codemirror_rs::{
    Change, ChangeSet, ConfigurationError, EditError, EditorSelection, EditorState, Extension,
    StateEffectType, Transaction,
    collab::{
        Collab, CollabConfig, CollabError, Update, collab, get_synced_version, receive_updates,
        sendable_updates,
    },
    transaction_filter,
};
use serde_json::{Value, json};

#[test]
fn installed_replays_replaced_receipts() {
    replay(false);
}

#[test]
fn standalone_replays_replaced_receipts() {
    replay(true);
}

fn replay(standalone: bool) {
    let base = "é🦊a";
    let replacement = Arc::new(AtomicU64::new(0));
    let shares = Arc::new(AtomicUsize::new(0));
    let mark = StateEffectType::new();
    let share = {
        let (shares, mark) = (shares.clone(), mark.clone());
        move |transaction: &Transaction| {
            shares.fetch_add(1, Relaxed);
            transaction
                .effects()
                .iter()
                .filter(|e| e.get(&mark).is_some())
                .cloned()
                .collect()
        }
    };
    let mut state = EditorState::with_extensions(
        base,
        Extension::group([
            if standalone {
                Extension::default()
            } else {
                collab(CollabConfig::new("a", 7).with_shared_effects(share.clone()))
            },
            transaction_filter({
                let (replacement, mark) = (replacement.clone(), mark.clone());
                move |_, transaction| {
                    let mode = replacement.load(Relaxed);
                    if mode == 0 {
                        return Ok(transaction);
                    }
                    if mode == 99 {
                        // Keep the acknowledgement annotation on an altered transaction.
                        let changes = ChangeSet::single(Change::new(6..6, "λ"))?;
                        return Ok(transaction.with_changes(changes));
                    }
                    let changes = match mode {
                        14 => ChangeSet::single(Change::new(6..6, "λ"))?,
                        15 => ChangeSet::single(Change::new(0..2, "é"))?,
                        _ => ChangeSet::default(),
                    };
                    Ok(Transaction::new(changes)
                        .with_effects([mark.of(mode)])
                        .with_selection(EditorSelection::single(6, 6))
                        .with_time(mode))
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
    let receive = |state: &mut EditorState, session: &mut Option<Collab>, updates: &[Update]| {
        let from = version(state, session.as_ref());
        match session {
            Some(session) => session.receive_updates(state, from, updates),
            None => Ok(state.update(receive_updates(state, from, updates)?)?),
        }
    };
    let local =
        Transaction::new(ChangeSet::single(Change::new(base.len()..base.len(), "!")).unwrap())
            .with_time(11);
    match &mut session {
        Some(session) => session.apply_local(&mut state, local).unwrap(),
        None => state.update(local).unwrap(),
    }
    let original = queue(&state, session.as_ref());
    let mut synced = codemirror_rs::Text::new(base);
    for line in include_str!("fixtures/collab_receipt_replacement.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        match name {
            "local edit" => {}
            "acknowledgement replaced by local metadata" => {
                replacement.store(12, Relaxed);
                let bad = Update::new(
                    "a",
                    ChangeSet::single(Change::new(base.len()..base.len(), "?")).unwrap(),
                    base.len(),
                )
                .unwrap();
                assert_eq!(
                    receive(&mut state, &mut session, &[bad]),
                    Err(CollabError::MismatchedAcknowledgement)
                );
                assert_eq!(queue(&state, session.as_ref()), original);
                assert_eq!(version(&state, session.as_ref()), 7);
                assert_eq!(state.text().as_str(), "é🦊a!");
                assert_eq!(state.selection(), &EditorSelection::single(0, 0));
                receive(&mut state, &mut session, &original).unwrap();
            }
            "empty receipt replaced by local metadata" => {
                replacement.store(13, Relaxed);
                receive(&mut state, &mut session, &[]).unwrap();
            }
            "acknowledgement replaced by a local text edit" => {
                let pending = queue(&state, session.as_ref());
                replacement.store(99, Relaxed);
                assert_eq!(
                    receive(&mut state, &mut session, &original),
                    Err(CollabError::Edit(EditError::Configuration(
                        ConfigurationError::InvalidFieldData
                    )))
                );
                assert_eq!(queue(&state, session.as_ref()), pending);
                assert_eq!(version(&state, session.as_ref()), 7);
                assert_eq!(state.text().as_str(), "é🦊a!");
                assert_eq!(state.selection(), &EditorSelection::single(6, 6));
                replacement.store(14, Relaxed);
                receive(&mut state, &mut session, &original).unwrap();
            }
            "empty receipt replaced by a same-text edit" => {
                replacement.store(15, Relaxed);
                receive(&mut state, &mut session, &[]).unwrap();
            }
            "retry acknowledgement" => {
                replacement.store(0, Relaxed);
                receive(&mut state, &mut session, &original).unwrap();
                original[0].apply_to(&mut synced).unwrap();
            }
            "acknowledge replacement edits and effects" => {
                let pending = queue(&state, session.as_ref());
                receive(&mut state, &mut session, &pending).unwrap();
                for update in pending {
                    update.apply_to(&mut synced).unwrap();
                }
            }
            _ => panic!("unexpected stage: {name}"),
        }
        let mut optimistic = synced.clone();
        let pending: Vec<_> = queue(&state, session.as_ref())
            .iter()
            .map(|update| {
                let changes = update.changes().to_utf16_json(&optimistic).unwrap();
                update.apply_to(&mut optimistic).unwrap();
                let origin = update.origin().unwrap();
                if origin.time() == Some(11) {
                    assert!(std::ptr::eq(origin, original[0].origin().unwrap()));
                }
                let marks: Vec<_> = update
                    .effects()
                    .iter()
                    .map(|effect| effect.get(&mark).unwrap())
                    .collect();
                json!([update.client_id(), changes, marks, origin.time()])
            })
            .collect();
        assert_eq!(
            json!({"name": name, "doc": state.text().as_str(),
                "selection": state.selection().main().head(), "version": version(&state, session.as_ref()),
                "shares": shares.swap(0, Relaxed), "pending": pending,
            }),
            row,
            "standalone={standalone}, {name}"
        );
        assert_eq!(state.text(), &optimistic);
    }
}
