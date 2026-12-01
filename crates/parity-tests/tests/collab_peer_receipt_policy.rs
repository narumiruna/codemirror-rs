use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, ConfigurationError, EditError, EditorState, History, Text, Transaction,
    TransactionCoordinates,
    collab::{CollabConfig, Update, collab, collab_state, receive_updates},
};
use serde_json::{Value, json};

#[test]
fn peer_receipts_cannot_become_local_undo_entries_or_lose_their_remote_marker() {
    let mut authority = Text::new("é🦊x");
    let state = EditorState::with_extensions(authority.as_str(), collab(CollabConfig::new("a", 7)))
        .unwrap();
    let mut history = History::new(state);
    let edit = |range, insert| ChangeSet::single(Change::new(range, insert)).unwrap();
    let peer = Update::new("b", edit(0..2, "猫"), authority.len()).unwrap();

    for row in include_str!("fixtures/collab_peer_receipt_policy.jsonl").lines() {
        let expected: Value = serde_json::from_str(row).unwrap();
        let name = expected["name"].as_str().unwrap();
        match name {
            "local" => {
                history
                    .update(
                        Transaction::new(edit(6..6, "!")).with_user_event("input.type"),
                        (),
                        |_| (None, ()),
                    )
                    .unwrap();
            }
            "peer" => {
                let before = history.state().clone();
                let session = collab_state(&before).unwrap().unwrap();
                let receipt = receive_updates(&before, 7, std::slice::from_ref(&peer)).unwrap();
                let merge = |first: Transaction| {
                    first
                        .merge(
                            receipt.clone(),
                            before.text().len(),
                            TransactionCoordinates::Original,
                        )
                        .unwrap()
                };
                for (name, invalid) in [
                    (
                        "undo policy",
                        merge(Transaction::default().with_add_to_history(true)),
                    ),
                    (
                        "remote marker",
                        merge(Transaction::default().with_remote(false)),
                    ),
                ] {
                    assert_eq!(invalid.changes(), receipt.changes(), "{name}");
                    assert_eq!(
                        history.update(invalid, (), |_| (None, ())),
                        Err(EditError::Configuration(
                            ConfigurationError::InvalidFieldData
                        )),
                        "{name}"
                    );
                    assert_eq!(history.state().text(), before.text());
                    assert_eq!(history.state().selection(), before.selection());
                    assert_eq!((history.undo_depth(), history.redo_depth()), (1, 0));
                    assert!(Arc::ptr_eq(
                        &session,
                        &collab_state(history.state()).unwrap().unwrap()
                    ));
                }
                // Host metadata that leaves the receipt policy intact remains valid.
                history
                    .update(
                        merge(Transaction::default().with_scroll_into_view()),
                        (),
                        |_| (None, ()),
                    )
                    .unwrap();
                peer.apply_to(&mut authority).unwrap();
            }
            "undo local" => assert_eq!(history.undo(), Some(())),
            "echo" => {
                let state = history.state();
                let session = collab_state(state).unwrap().unwrap();
                let pending = session.sendable_updates();
                let receipt = receive_updates(state, session.synced_version(), pending).unwrap();
                history.update(receipt, (), |_| (None, ())).unwrap();
                for update in pending {
                    update.apply_to(&mut authority).unwrap();
                }
            }
            _ => panic!("unexpected replay step: {name}"),
        }
        let session = collab_state(history.state()).unwrap().unwrap();
        let mut base = authority.clone();
        let pending = session
            .sendable_updates()
            .iter()
            .map(|update| {
                let wire = update.changes().to_utf16_json(&base).unwrap();
                update.apply_to(&mut base).unwrap();
                wire
            })
            .collect::<Vec<_>>();
        assert_eq!(base, *history.state().text(), "{name}: optimistic replay");
        assert_eq!(
            json!({"name": name, "doc": history.state().text().as_str(),
                "version": session.synced_version(), "depth": [history.undo_depth(), history.redo_depth()],
                "pending": pending}),
            expected,
            "{name}"
        );
    }
}
