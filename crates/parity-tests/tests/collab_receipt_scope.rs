use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Change, ChangePermission, ChangeSet, EditError, EditorState, Extension, StateField, Text,
    Transaction, TransactionExtension, change_filter,
    collab::{
        Collab, CollabConfig, Update, collab, get_synced_version, receive_updates, sendable_updates,
    },
    transaction_extender, transaction_filter,
};
use serde_json::{Value, json};

#[test]
fn installed_receipts_bind_the_optimistic_base_before_dispatch() {
    replay(false);
}

#[test]
fn standalone_receipts_bind_the_optimistic_base_before_hooks() {
    replay(true);
}

fn replay(standalone: bool) {
    let source = Text::new("é🦊a");
    let observed = StateField::new(
        |_| Ok(Value::Null),
        |_, update| {
            let tr = update.transaction();
            Ok(json!([scope(tr, update.start().text()), tr.is_remote()]))
        },
    );
    let hooks = Arc::new(Mutex::new(Vec::new()));
    let observe = |name| {
        let hooks = hooks.clone();
        move |base: &Text, tr: &Transaction| {
            hooks.lock().unwrap().push(json!([name, scope(tr, base)]));
        }
    };
    let mut state = EditorState::with_extensions(
        source.as_str(),
        Extension::group([
            if standalone {
                Extension::default()
            } else {
                collab(CollabConfig::new("local", 13))
            },
            observed.extension(),
            change_filter({
                let observe = observe("change filter");
                move |start, tr| {
                    observe(start.text(), tr);
                    ChangePermission::Allow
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
    let mut session = standalone.then(|| Collab::new("local", 13, &state));
    let insert =
        Transaction::new(ChangeSet::single(Change::new(source.len()..source.len(), "界")).unwrap());
    if let Some(session) = &mut session {
        session.apply_local(&mut state, insert).unwrap();
    } else {
        state.update(insert).unwrap();
    }
    let queue = |state: &EditorState, session: Option<&Collab>| match session {
        Some(session) => session.sendable_updates().to_vec(),
        None => sendable_updates(state).unwrap(),
    };
    let version = |state: &EditorState, session: Option<&Collab>| match session {
        Some(session) => session.synced_version(),
        None => get_synced_version(state).unwrap(),
    };
    for line in include_str!("fixtures/collab_receipt_scope.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let name = expected["name"].as_str().unwrap();
        let updates = match name {
            "no new updates with pending" | "no new updates on empty document" => Vec::new(),
            "echo only" => queue(&state, session.as_ref()),
            "empty peer edit with pending" => {
                vec![Update::new("peer", ChangeSet::default(), source.len()).unwrap()]
            }
            "delete document" => {
                let len = state.text().len();
                let changes = ChangeSet::single(Change::new(0..len, "")).unwrap();
                vec![Update::new("peer", changes, len).unwrap()]
            }
            _ => panic!("unexpected receipt: {name}"),
        };
        hooks.lock().unwrap().clear();
        let from = version(&state, session.as_ref());
        if let Some(session) = &mut session {
            session.receive_updates(&mut state, from, &updates).unwrap();
        } else {
            let receipt = receive_updates(&state, from, &updates).unwrap();
            assert_eq!(scope(&receipt, state.text()), expected["scope"], "{name}");
            assert!(hooks.lock().unwrap().is_empty());
            state.update(receipt).unwrap();
        }
        let seen = state.context().field(&observed).unwrap().unwrap();
        assert_eq!(
            json!({"name": name, "scope": seen[0], "remote": seen[1],
                "hooks": *hooks.lock().unwrap(), "text": state.text().as_str(),
                "version": version(&state, session.as_ref()), "pending": queue(&state, session.as_ref()).len()}),
            expected,
            "{name}"
        );
    }
}

fn scope(tr: &Transaction, base: &Text) -> Value {
    let mut wrong_length = Text::new(format!("x{}", base.as_str()));
    json!({
        "wire": tr.changes().to_utf16_json(base).unwrap(),
        "rejectsWrongLength": tr.changes().apply_to(&mut wrong_length) == Err(EditError::MismatchedLength),
    })
}
