use std::ptr;

use codemirror_rs::{
    Assoc, ChangeDesc, ChangeSet, EditError, EditorState, MapMode, StateEffectType, Text,
    Transaction,
    collab::{
        AuthorityUpdate, CollabConfig, CollabError, Update, UpdateDescription, collab,
        rebase_updates, rebase_updates_described, rebase_updates_mixed, sendable_updates,
    },
};
use serde_json::{Value, json};

#[test]
fn mixed_authority_history_matches_pinned_rebase() {
    for line in include_str!("fixtures/collab_mixed_history.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let source = case["source"].as_str().unwrap();
        let mark = StateEffectType::with_mapping(|pos, desc| {
            desc.map_pos(*pos, Assoc::After, MapMode::TrackDel)
        });
        let config = CollabConfig::new("a", 7).with_shared_effects(|tr| tr.effects().to_vec());
        let mut editor = EditorState::with_extensions(source, collab(config)).unwrap();
        for input in case["local"].as_array().unwrap() {
            let changes = ChangeSet::from_utf16_json(&input["changes"], editor.text()).unwrap();
            let mut after = editor.text().clone();
            changes.apply_to(&mut after).unwrap();
            let effects = input["at"]
                .as_u64()
                .map(|at| mark.of(byte_at_utf16(after.as_str(), at as usize)));
            editor
                .update(Transaction::new(changes).with_effects(effects))
                .unwrap();
        }
        let submitted = sendable_updates(&editor).unwrap();
        let mut authority = Text::new(source);
        let history = case["history"].as_array().unwrap();
        let updates: Vec<_> = history
            .iter()
            .map(|entry| {
                let changes = ChangeSet::from_utf16_json(&entry["changes"], &authority).unwrap();
                let update =
                    Update::new(entry["client"].as_str().unwrap(), changes, authority.len())
                        .unwrap();
                update.apply_to(&mut authority).unwrap();
                update
            })
            .collect();
        assert_eq!(json!(authority.as_str()), case["authority"], "{name}");
        let descriptions: Vec<_> = updates
            .iter()
            .map(|update| UpdateDescription {
                client_id: update.client_id(),
                changes: update.change_desc(),
            })
            .collect();
        let over: Vec<_> = (0..updates.len())
            .map(|i| {
                if history[i]["described"].as_bool().unwrap() {
                    AuthorityUpdate::Description(descriptions[i])
                } else {
                    AuthorityUpdate::Full(&updates[i])
                }
            })
            .collect();
        let result = rebase_updates_mixed(&submitted, &over);
        if case["nativeRejection"].is_string() {
            // The reference drops the first submission by ID even when the echo
            // differs. Native checks apply to each entry, not to the whole history.
            assert_eq!(case["pending"].as_array().unwrap().len(), 1, "{name}");
            assert_eq!(
                result,
                Err(CollabError::MismatchedAcknowledgement),
                "{name}"
            );
            continue;
        }
        let verify = |pending: Vec<Update>| {
            let mut authority = authority.clone();
            let wire: Vec<_> = pending
                .iter()
                .map(|update| {
                    let changes = update.changes().to_utf16_json(&authority).unwrap();
                    update.apply_to(&mut authority).unwrap();
                    let marks: Vec<_> = update
                        .effects()
                        .iter()
                        .map(|effect| effect.get(&mark).unwrap())
                        .collect();
                    let origin = update.origin_context();
                    if let Some(origin) = origin {
                        assert!(submitted.iter().any(|initial| {
                            initial
                                .origin_context()
                                .is_some_and(|initial| ptr::eq(origin, initial))
                        }));
                    }
                    json!({"client": update.client_id(), "changes": changes, "marks": marks,
                        "origin": origin.is_some()})
                })
                .collect();
            assert_eq!(json!(wire), case["pending"], "{name}");
            assert_eq!(json!(authority.as_str()), case["optimistic"], "{name}");
        };
        verify(result.unwrap());
        if over
            .iter()
            .all(|entry| matches!(entry, AuthorityUpdate::Full(_)))
        {
            verify(rebase_updates(&submitted, &updates).unwrap());
        }
        if over
            .iter()
            .all(|entry| matches!(entry, AuthorityUpdate::Description(_)))
        {
            verify(rebase_updates_described(&submitted, &descriptions).unwrap());
        }
    }
}

#[test]
fn mixed_history_checks_coordinate_lengths_without_a_base_document() {
    let full = Update::new("b", ChangeSet::default(), 4).unwrap();
    let changes = ChangeDesc::from_json(&json!([5, -1])).unwrap();
    let described = AuthorityUpdate::Description(UpdateDescription {
        client_id: "c",
        changes: &changes,
    });
    for history in [
        [AuthorityUpdate::Full(&full), described],
        [described, AuthorityUpdate::Full(&full)],
    ] {
        assert_eq!(
            rebase_updates_mixed(&[], &history),
            Err(CollabError::Edit(EditError::MismatchedLength))
        );
    }
}

fn byte_at_utf16(text: &str, at: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units == at {
            return byte;
        }
        units += ch.len_utf16();
    }
    assert_eq!(units, at);
    text.len()
}
