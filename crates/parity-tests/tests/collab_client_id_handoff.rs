use std::{collections::BTreeMap, ptr, sync::Arc};

use codemirror_rs::{
    Change, ChangeSet, Compartment, ConfigurationError, EditError, EditorState, Extension,
    StateEffectType, StateField, Text, Transaction,
    collab::{
        CollabConfig, CollabError, Update, collab, collab_state, get_client_id, get_synced_version,
        is_remote, receive_updates, sendable_updates,
    },
};
use serde_json::{Value, json};

#[test]
fn live_id_handoff_matches_pinned_history_and_still_checks_echoes() {
    let slot = Compartment::new();
    let reject = StateEffectType::new();
    let guard = StateField::new(|_| Ok(()), {
        let reject = reject.clone();
        move |(), update| {
            if update
                .transaction()
                .effects()
                .iter()
                .any(|e| e.get(&reject).is_some())
            {
                return Err(ConfigurationError::InvalidFieldData);
            }
            Ok(())
        }
    });
    let mut state = EditorState::with_extensions(
        "é🦊x",
        Extension::group([
            slot.of(collab(CollabConfig::new("old", 7))),
            guard.extension(),
        ]),
    )
    .unwrap();
    let invalid_state = Err(EditError::Configuration(
        ConfigurationError::InvalidFieldData,
    ));
    let mut authority = state.text().clone();
    let mut origins = BTreeMap::<u64, Update>::new();
    for line in include_str!("fixtures/collab_client_id_handoff.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let action = &row["action"];
        let version = get_synced_version(&state).unwrap();
        let before = collab_state(&state).unwrap().unwrap();
        let selection = state.selection().clone();
        let text = state.text().clone();
        let unchanged = |state: &EditorState| {
            assert!(Arc::ptr_eq(&collab_state(state).unwrap().unwrap(), &before));
            assert_eq!(state.text(), &text);
            assert_eq!(state.selection(), &selection);
        };
        let transaction = if let Some(client) = action["client"].as_str() {
            let stale = receive_updates(&state, version, &[]).unwrap();
            let config =
                CollabConfig::new(client, action["startVersion"].as_u64().unwrap() as usize);
            let transaction =
                Transaction::default().with_effects([slot.reconfigure(collab(config))]);
            let mut renamed = state.clone();
            renamed.update(transaction.clone()).unwrap();
            assert_eq!(renamed.update(stale), invalid_state);
            assert_eq!(get_synced_version(&renamed), Ok(version));
            assert_eq!(
                sendable_updates(&renamed).unwrap(),
                before.sendable_updates()
            );
            transaction
        } else if action["echo"] == true {
            let pending = before.sendable_updates();
            let late = Update::new("old", pending[0].changes().clone(), authority.len()).unwrap();
            assert_eq!(
                receive_updates(&state, version, &[late]).unwrap_err(),
                CollabError::UnexpectedAcknowledgement,
            );
            unchanged(&state);
            let receipt = receive_updates(&state, version, pending).unwrap();
            for update in pending {
                update.apply_to(&mut authority).unwrap();
            }
            receipt
        } else if let Some(wires) = action["batch"].as_array() {
            let mut accepted = authority.clone();
            let mut batch = Vec::new();
            for wire in wires {
                let incoming = update(wire[0].as_str().unwrap(), &wire[1], &accepted);
                incoming.apply_to(&mut accepted).unwrap();
                batch.push(incoming);
            }
            if !batch.is_empty() {
                assert_eq!(
                    receive_updates(&state, version + 1, &batch).unwrap_err(),
                    CollabError::UnexpectedVersion {
                        expected: version,
                        received: version + 1
                    },
                );
                let mut prefixed = authority.clone();
                batch[0].apply_to(&mut prefixed).unwrap();
                let wrong_bytes = update("old", &json!([5, [0, "."]]), &prefixed);
                let wrong_geometry = update("old", &json!([4, [0, "!"], 1]), &prefixed);
                for bad in [wrong_bytes, wrong_geometry] {
                    assert_eq!(
                        receive_updates(&state, version, &[batch[0].clone(), bad]).unwrap_err(),
                        CollabError::MismatchedAcknowledgement,
                    );
                }
                unchanged(&state);

                // Once a local edit uses the adopted ID, it cannot be treated as
                // another peer's ID even if an older update is still at the head.
                let mut published = state.clone();
                let at = published.text().len();
                let changes = ChangeSet::single(Change::new(at..at, "+")).unwrap();
                published.update(Transaction::new(changes)).unwrap();
                assert_eq!(
                    sendable_updates(&published)
                        .unwrap()
                        .last()
                        .unwrap()
                        .client_id(),
                    "new"
                );
                assert_eq!(
                    receive_updates(&published, version, &batch).unwrap_err(),
                    CollabError::UnexpectedAcknowledgement,
                );
            }
            let receipt = receive_updates(&state, version, &batch).unwrap();
            if !batch.is_empty() {
                assert_eq!(
                    state.update(receipt.clone().with_effects([reject.of(())])),
                    invalid_state
                );
                unchanged(&state);
            }
            authority = accepted;
            receipt
        } else {
            Transaction::new(ChangeSet::from_utf16_json(&action["changes"], state.text()).unwrap())
                .with_time(action["time"].as_u64().unwrap())
        };
        assert_eq!(is_remote(&transaction), row["remote"] == true, "{name}");
        state.update(transaction).unwrap();
        assert_eq!(get_client_id(&state).unwrap(), row["client"], "{name}");
        assert_eq!(
            json!(get_synced_version(&state).unwrap()),
            row["version"],
            "{name}"
        );
        assert_eq!(state.text().as_str(), row["doc"], "{name}");
        assert_eq!(authority.as_str(), row["authority"], "{name}");
        let mut optimistic = authority.clone();
        let mut pending = Vec::new();
        for update in sendable_updates(&state).unwrap() {
            let origin = update.origin().unwrap();
            let time = origin.time().unwrap();
            if let Some(initial) = origins.get(&time) {
                assert!(ptr::eq(initial.origin().unwrap(), origin), "{name}");
            }
            pending.push(json!([
                update.client_id(),
                update.changes().to_utf16_json(&optimistic).unwrap(),
                time
            ]));
            update.apply_to(&mut optimistic).unwrap();
            origins.insert(time, update);
        }
        assert_eq!(&optimistic, state.text(), "{name}");
        assert_eq!(json!(pending), row["pending"], "{name}");
    }
    assert_eq!(state.text(), &authority);
    assert!(sendable_updates(&state).unwrap().is_empty());
    let version = get_synced_version(&state).unwrap();
    let id = get_client_id(&state).unwrap();
    let extra = Update::new(id, ChangeSet::default(), authority.len()).unwrap();
    assert_eq!(
        receive_updates(&state, version, &[extra]).unwrap_err(),
        CollabError::UnexpectedAcknowledgement,
    );
}

fn update(id: &str, wire: &Value, base: &Text) -> Update {
    Update::new(
        id,
        ChangeSet::from_utf16_json(wire, base).unwrap(),
        base.len(),
    )
    .unwrap()
}
