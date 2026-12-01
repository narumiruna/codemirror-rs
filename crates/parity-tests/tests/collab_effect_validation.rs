//! Check effect mapping order and keep rejected echoes from running mappers.

use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Assoc, ChangeSet, EditorState, Extension, MapMode, StateEffect, StateEffectType, StateField,
    Text, Transaction,
    collab::{
        Collab, CollabConfig, CollabError, Update, collab, get_synced_version, receive_updates,
        sendable_updates,
    },
};
use serde_json::{Value, json};

type Mark = StateEffectType<(String, usize)>;

#[test]
fn installed_receipts_validate_echoes_before_mapping_effects() {
    replay(true);
}

#[test]
fn standalone_receipts_validate_echoes_before_mapping_effects() {
    replay(false);
}

fn replay(installed: bool) {
    let mut rejected_calls = Vec::new();
    for line in include_str!("fixtures/collab_effect_validation.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let source = case["source"].as_str().unwrap();
        let from = number(&case["version"]);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mark = Mark::with_mapping({
            let calls = calls.clone();
            move |(label, pos), desc| {
                calls.lock().unwrap().push(json!([label, desc.is_empty()]));
                Some((
                    label.clone(),
                    desc.map_pos(*pos, Assoc::After, MapMode::TrackDel)?,
                ))
            }
        });
        let seen = StateField::new(|_| Ok(Value::Null), {
            let mark = mark.clone();
            move |old: &Value, update| {
                let tr = update.transaction();
                Ok(if tr.is_remote() {
                    marks(tr.effects(), &mark)
                } else {
                    old.clone()
                })
            }
        });
        let share = |tr: &Transaction| tr.effects().to_vec();
        let extension = if installed {
            collab(CollabConfig::new("a", from).with_shared_effects(share))
        } else {
            Extension::default()
        };
        let mut state =
            EditorState::with_extensions(source, Extension::group([extension, seen.extension()]))
                .unwrap();
        let mut session =
            (!installed).then(|| Collab::new("a", from, &state).with_shared_effects(share));
        for wire in case["local"].as_array().unwrap() {
            let update = decode(wire, state.text(), &mark);
            let transaction =
                Transaction::new(update.changes().clone()).with_effects(update.effects().to_vec());
            if let Some(session) = &mut session {
                session.apply_local(&mut state, transaction).unwrap();
            } else {
                state.update(transaction).unwrap();
            }
        }
        let mut authority = Text::new(source);
        let updates: Vec<_> = case["batch"]
            .as_array()
            .unwrap()
            .iter()
            .map(|wire| {
                let update = decode(wire, &authority, &mark);
                update.apply_to(&mut authority).unwrap();
                update
            })
            .collect();
        assert_eq!(authority.as_str(), case["authority"], "{name}");
        let queue = |state: &EditorState, session: Option<&Collab>| {
            session.map_or_else(
                || sendable_updates(state).unwrap(),
                |s| s.sendable_updates().to_vec(),
            )
        };
        let before = (
            state.text().clone(),
            state.selection().clone(),
            queue(&state, session.as_ref()),
        );
        calls.lock().unwrap().clear();
        let result = if let Some(session) = &mut session {
            session.receive_updates(&mut state, from, &updates)
        } else {
            receive_updates(&state, from, &updates)
                .and_then(|tr| state.update(tr).map_err(Into::into))
        };
        let version = session.as_ref().map_or_else(
            || get_synced_version(&state).unwrap(),
            Collab::synced_version,
        );
        let pending = queue(&state, session.as_ref());
        let seen = state.context().field(&seen).unwrap().unwrap();
        let calls = json!(*calls.lock().unwrap());
        if let Some(rejection) = case["nativeRejection"].as_str() {
            let error = match rejection {
                "bytes" => CollabError::MismatchedAcknowledgement,
                "unexpected" => CollabError::UnexpectedAcknowledgement,
                _ => unreachable!(),
            };
            assert_eq!(result, Err(error), "{name}");
            assert_eq!(version, from, "{name}");
            assert_eq!(
                (state.text().clone(), state.selection().clone(), pending),
                before,
                "{name}"
            );
            assert!(seen.is_null(), "{name}");
            if calls != json!([]) {
                rejected_calls.push((name.to_owned(), calls));
            }
        } else {
            result.unwrap();
            assert_eq!(state.text().as_str(), case["text"], "{name}");
            assert_eq!(version, number(&case["synced"]), "{name}");
            assert_eq!(*seen, case["marks"], "{name}");
            assert_eq!(calls, case["calls"], "{name}");
            let pending: Vec<_> = pending.iter().map(|update| {
                let changes = update.changes().to_utf16_json(&authority).unwrap();
                update.apply_to(&mut authority).unwrap();
                json!({"changes": changes, "marks": marks(update.effects(), &mark), "origin": update.origin().is_some()})
            }).collect();
            assert_eq!(json!(pending), case["pending"], "{name}");
            assert_eq!(&authority, state.text(), "{name}");
        }
    }
    assert!(
        rejected_calls.is_empty(),
        "rejected echoes called effect mappers: {rejected_calls:?}"
    );
}

fn decode(wire: &Value, text: &Text, mark: &Mark) -> Update {
    let changes = ChangeSet::from_utf16_json(&wire["changes"], text).unwrap();
    let mut after = text.clone();
    changes.apply_to(&mut after).unwrap();
    let effects = wire["marks"].as_array().unwrap().iter().map(|value| {
        let mut offset = number(&value[1]);
        let bytes = after
            .as_str()
            .chars()
            .take_while(|c| {
                if offset == 0 {
                    return false;
                }
                offset -= c.len_utf16();
                true
            })
            .map(char::len_utf8)
            .sum();
        assert_eq!(offset, 0);
        mark.of((value[0].as_str().unwrap().to_owned(), bytes))
    });
    Update::new(wire["client"].as_str().unwrap(), changes, text.len())
        .unwrap()
        .with_effects(effects)
}

fn marks(effects: &[StateEffect], mark: &Mark) -> Value {
    json!(
        effects
            .iter()
            .filter_map(|effect| effect.get(mark))
            .collect::<Vec<_>>()
    )
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
