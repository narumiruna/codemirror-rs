use std::{
    ptr,
    sync::{Arc, Mutex},
    time::UNIX_EPOCH,
};

use codemirror_rs::{
    Assoc, Change, ChangePermission, ChangeSet, EditorSelection, EditorState, Extension, MapMode,
    StateEffect, StateEffectType, Transaction, TransactionExtension, change_filter,
    collab::{
        Collab, CollabConfig, CollabError, Update, collab, get_synced_version, receive_updates,
        sendable_updates,
    },
    transaction_extender, transaction_filter,
};
use serde_json::{Value, json};

const SOURCE: &str = "é🦊\r\nx\ry";
const FALLBACK: u64 = 19;

#[derive(Default)]
struct Session(Option<Collab>);

impl Session {
    fn apply_local(&mut self, state: &mut EditorState, tr: Transaction) -> Result<(), CollabError> {
        if let Some(session) = &mut self.0 {
            session.apply_local(state, tr)
        } else {
            state.update(tr).map_err(Into::into)
        }
    }

    fn receive_updates(
        &mut self,
        state: &mut EditorState,
        version: usize,
        updates: &[Update],
    ) -> Result<(), CollabError> {
        if let Some(session) = &mut self.0 {
            session.receive_updates(state, version, updates)
        } else {
            let receipt = receive_updates(state, version, updates)?;
            state.update(receipt).map_err(Into::into)
        }
    }

    fn pending(&self, state: &EditorState) -> Vec<Update> {
        self.0.as_ref().map_or_else(
            || sendable_updates(state).unwrap(),
            |s| s.sendable_updates().to_vec(),
        )
    }

    fn version(&self, state: &EditorState) -> usize {
        self.0.as_ref().map_or_else(
            || get_synced_version(state).unwrap(),
            Collab::synced_version,
        )
    }
}

#[test]
fn standalone_local_hooks_share_the_pinned_timestamp_before_publication() {
    check_local_hook_times(false);
}

#[test]
fn installed_local_hooks_share_the_pinned_timestamp_before_publication() {
    check_local_hook_times(true);
}

fn check_local_hook_times(installed: bool) {
    let hooks = Arc::new(Mutex::new(Vec::new()));
    let note = {
        let hooks = hooks.clone();
        move |tr: &Transaction| {
            if tr.is_user_event("input") {
                hooks.lock().unwrap().push(tr.time());
            }
        }
    };
    let mark =
        StateEffectType::with_mapping(|(event, pos, time): &(String, usize, u64), changes| {
            changes
                .map_pos(*pos, Assoc::After, MapMode::Simple)
                .map(|pos| (event.clone(), pos, *time))
        });
    let share = {
        let mark = mark.clone();
        move |tr: &Transaction| {
            tr.effects()
                .iter()
                .filter(|effect| effect.get(&mark).is_some())
                .cloned()
                .collect()
        }
    };
    let configured = if installed {
        collab(CollabConfig::new("a", 7).with_shared_effects(share.clone()))
    } else {
        Extension::default()
    };
    let mut state = EditorState::with_extensions(
        SOURCE,
        Extension::group([
            configured,
            change_filter({
                let note = note.clone();
                move |_, tr| {
                    note(tr);
                    ChangePermission::Allow
                }
            }),
            transaction_filter({
                let note = note.clone();
                move |_, tr| {
                    note(&tr);
                    Ok(tr)
                }
            }),
            transaction_extender({
                let mark = mark.clone();
                move |_, tr| {
                    note(tr);
                    if !tr.is_user_event("input") {
                        return TransactionExtension::default();
                    }
                    let effects = tr
                        .time()
                        .map(|time| {
                            mark.of((
                                tr.user_event().unwrap().to_owned(),
                                tr.selection().unwrap().main().head(),
                                time,
                            ))
                        })
                        .into_iter()
                        .collect();
                    TransactionExtension {
                        effects,
                        annotations: vec![Transaction::time_annotation().of(FALLBACK)],
                        ..Default::default()
                    }
                }
            }),
        ]),
    )
    .unwrap();
    let mut session =
        Session((!installed).then(|| Collab::new("a", 7, &state).with_shared_effects(share)));
    let mut peer = EditorState::with_extensions(SOURCE, collab(CollabConfig::new("b", 7))).unwrap();
    let show = |effects: &[StateEffect], doc: &str| -> Vec<Value> {
        effects
            .iter()
            .filter_map(|effect| effect.get(&mark))
            .map(|(event, pos, time)| {
                assert!(doc.is_char_boundary(*pos));
                json!([event, pos, time_label(Some(*time))])
            })
            .collect()
    };
    let edit = |range, insert| ChangeSet::single(Change::new(range, insert)).unwrap();
    let cursor = |pos| EditorSelection::single(pos, pos);
    let mut originals = Vec::<Update>::new();
    for line in include_str!("fixtures/collab_local_effect_hooks.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let name = expected["name"].as_str().unwrap();
        let mut delivered = Vec::new();
        match name {
            "automatic effect" => {
                let before = epoch_millis();
                session
                    .apply_local(
                        &mut state,
                        Transaction::default()
                            .with_selection(cursor(6))
                            .with_user_event("input.mark"),
                    )
                    .unwrap();
                let actual = hooks.lock().unwrap()[0];
                assert!(
                    actual.is_some_and(|time| (before..=epoch_millis()).contains(&time)),
                    "change filter did not see the automatic timestamp: {actual:?}"
                );
            }
            "explicit zero" => {
                session
                    .apply_local(
                        &mut state,
                        Transaction::new(edit(8..9, "λ"))
                            .with_selection(cursor(10))
                            .with_user_event("input.replace")
                            .with_time(0),
                    )
                    .unwrap();
                originals = session.pending(&state);
            }
            "peer prefix" => {
                let prefix = Update::new("c", edit(0..0, "😀"), SOURCE.len()).unwrap();
                let batch = std::slice::from_ref(&prefix);
                session.receive_updates(&mut state, 7, batch).unwrap();
                peer.update(receive_updates(&peer, 7, batch).unwrap())
                    .unwrap();
                for (mapped, original) in session.pending(&state).iter().zip(&originals) {
                    assert!(ptr::eq(
                        mapped.origin().unwrap(),
                        original.origin().unwrap()
                    ));
                }
            }
            "exact echoes" => {
                let echoes = session.pending(&state);
                let wrong = Update::new("a", edit(12..13, "μ"), peer.text().len()).unwrap();
                let text = state.text().clone();
                let selection = state.selection().clone();
                assert_eq!(
                    session.receive_updates(&mut state, 8, &[echoes[0].clone(), wrong]),
                    Err(CollabError::MismatchedAcknowledgement)
                );
                assert_eq!(session.pending(&state), echoes);
                assert_eq!(session.version(&state), 8);
                assert_eq!(state.text(), &text);
                assert_eq!(state.selection(), &selection);

                session.receive_updates(&mut state, 8, &echoes).unwrap();
                let receipt = receive_updates(&peer, 8, &echoes).unwrap();
                peer.update(receipt.clone()).unwrap();
                delivered = show(receipt.effects(), peer.text().as_str());
                assert_eq!(get_synced_version(&peer), Ok(10));
            }
            _ => panic!("unexpected stage: {name}"),
        }
        let times = std::mem::take(&mut *hooks.lock().unwrap());
        if let Some(first) = times.first() {
            assert!(times.iter().all(|time| time == first));
            assert_eq!(
                session
                    .pending(&state)
                    .last()
                    .unwrap()
                    .origin()
                    .unwrap()
                    .time(),
                *first
            );
        }
        let mut doc = peer.text().clone();
        let pending: Vec<_> = session
            .pending(&state)
            .iter()
            .map(|update| {
                let edits: Vec<_> = update
                    .changes()
                    .changes()
                    .map(|(range, insert)| json!([range.start, range.end, insert]))
                    .collect();
                update.apply_to(&mut doc).unwrap();
                let time = update.origin().unwrap().time();
                for effect in update.effects() {
                    assert_eq!(Some(effect.get(&mark).unwrap().2), time);
                }
                json!({"clientID": update.client_id(), "edits": edits, "time": time_label(time),
                "effects": show(update.effects(), doc.as_str())})
            })
            .collect();
        assert_eq!(&doc, state.text());
        assert_eq!(
            json!({"name": name, "hooks": times.into_iter().map(time_label).collect::<Vec<_>>(),
            "text": state.text().as_str(), "selection": state.selection().main().head(),
            "version": session.version(&state), "pending": pending, "delivered": delivered}),
            expected
        );
    }
}

fn time_label(time: Option<u64>) -> Value {
    match time {
        Some(time) if time > FALLBACK => json!("auto"),
        _ => json!(time),
    }
}

fn epoch_millis() -> u64 {
    UNIX_EPOCH
        .elapsed()
        .unwrap()
        .as_millis()
        .try_into()
        .unwrap()
}
