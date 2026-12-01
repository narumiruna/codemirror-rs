use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Change, ChangePermission, ChangeSet, EditError, EditorState, Extension, StateEffectType, Text,
    Transaction, TransactionCoordinates, TransactionExtension, change_filter,
    collab::{
        Collab, CollabConfig, collab, get_client_id, get_synced_version, receive_updates,
        sendable_updates,
    },
    transaction_extender, transaction_filter,
};
use serde_json::{Value, json};

#[test]
fn standalone_local_drafts_bind_the_start_length_before_hooks() {
    replay(true, |name| name.starts_with("raw"));
}

#[test]
fn standalone_collab_keeps_bound_identity_in_shared_effects_and_origins() {
    replay(true, |name| !name.starts_with("raw"));
}

#[test]
fn installed_collab_keeps_local_spec_scope() {
    replay(false, |_| true);
}

fn replay(standalone: bool, keep: impl Fn(&str) -> bool) {
    let source = Text::new("é🦊z");
    let mark = StateEffectType::new();
    for line in include_str!("fixtures/collab_local_scope.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let name = expected["name"].as_str().unwrap();
        if !keep(name) {
            continue;
        }
        let hooks = Arc::new(Mutex::new(Vec::new()));
        let observe = |name| {
            let hooks = hooks.clone();
            move |base: &Text, tr: &Transaction| {
                hooks
                    .lock()
                    .unwrap()
                    .push(json!([name, scope(tr.changes(), base)]));
            }
        };
        let share = {
            let observe = observe("shared effects");
            let mark = mark.clone();
            move |context: &codemirror_rs::collab::SharedEffectsContext<'_>| {
                let tr = context.transaction();
                observe(context.start().text(), tr);
                vec![mark.of(tr.changes().is_empty())]
            }
        };
        let config = CollabConfig::new("local", 11).with_shared_effects_state(share.clone());
        let mut state = EditorState::with_extensions(
            source.as_str(),
            Extension::group([
                if standalone {
                    Extension::default()
                } else {
                    collab(config)
                },
                change_filter({
                    let observe = observe("change filter");
                    let reject = name == "rejected edit";
                    move |start, tr| {
                        observe(start.text(), tr);
                        if reject {
                            ChangePermission::Reject
                        } else {
                            ChangePermission::Allow
                        }
                    }
                }),
                transaction_filter({
                    let observe = observe("transaction filter");
                    move |start, tr| {
                        observe(start.text(), &tr);
                        Ok(tr)
                    }
                }),
                transaction_extender({
                    let observe = observe("extender");
                    move |start, tr| {
                        observe(start.text(), tr);
                        TransactionExtension::default()
                    }
                }),
            ]),
        )
        .unwrap();
        let changes = match name {
            "raw insertion" => {
                ChangeSet::single(Change::new(source.len()..source.len(), "λ")).unwrap()
            }
            "raw effect only" => ChangeSet::default(),
            "bound effect only" => ChangeSet::from_utf16_json(&json!([4]), &source).unwrap(),
            "split unchanged sections" => {
                ChangeSet::from_utf16_json(&json!([1, 2, 1]), &source).unwrap()
            }
            "rejected edit" => ChangeSet::from_utf16_json(&json!([4, [0, "λ"]]), &source).unwrap(),
            _ => panic!("unexpected case: {name}"),
        };
        let tr = Transaction::new(changes);
        let mut session =
            standalone.then(|| Collab::new("local", 11, &state).with_shared_effects_state(share));
        if let Some(session) = &mut session {
            session.apply_local(&mut state, tr).unwrap();
        } else {
            let tr = state
                .resolve_transaction_specs([(TransactionCoordinates::Original, tr)])
                .unwrap();
            state.apply_resolved(tr).unwrap();
        }
        let before_echo = std::mem::take(&mut *hooks.lock().unwrap());
        let (client, base, pending) = match &session {
            Some(session) => (
                session.client_id().to_owned(),
                session.synced_version(),
                session.sendable_updates().to_vec(),
            ),
            None => (
                get_client_id(&state).unwrap(),
                get_synced_version(&state).unwrap(),
                sendable_updates(&state).unwrap(),
            ),
        };
        assert_eq!(pending.len(), 1, "{name}");
        let (echo, echo_pending) = if let Some(session) = &mut session {
            session.receive_updates(&mut state, base, &pending).unwrap();
            (session.synced_version(), session.sendable_updates().len())
        } else {
            state
                .update(receive_updates(&state, base, &pending).unwrap())
                .unwrap();
            (
                get_synced_version(&state).unwrap(),
                sendable_updates(&state).unwrap().len(),
            )
        };
        let update = &pending[0];
        let origin = update.origin().unwrap();
        assert_eq!(
            json!({"name": name, "hooks": before_echo, "text": state.text().as_str(),
            "client": client, "baseVersion": base, "echoVersion": echo, "echoPending": echo_pending,
            "update": scope(update.changes(), &source), "origin": scope(origin.changes(), &source),
            "mark": update.effects()[0].get(&mark).unwrap()}),
            expected,
            "{name}"
        );
    }
}

fn scope(changes: &ChangeSet, base: &Text) -> Value {
    let mut unrelated = Text::new(format!("{}x", base.as_str()));
    json!({"wire": changes.to_utf16_json(base).unwrap(), "empty": changes.is_empty(),
        "rejectsWrongLength": changes.apply_to(&mut unrelated) == Err(EditError::MismatchedLength)})
}
