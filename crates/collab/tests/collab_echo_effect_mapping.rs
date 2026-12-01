use std::sync::{Arc, Mutex};

use codemirror_collab::{CollabConfig, CollabError, Update, collab, collab_state, receive_updates};
use codemirror_state::{
    Assoc, Change, ChangeSet, EditorState, MapMode, StateEffectType, Transaction,
};

#[test]
fn inbound_effect_mapping_uses_the_wire_echo_not_the_local_edit() {
    let mut rows = Vec::new();
    for name in ["canonical", "split"] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mark = StateEffectType::with_mapping({
            let calls = calls.clone();
            move |pos, changes| {
                let kind = if changes.is_empty() {
                    "empty"
                } else if changes.changed_ranges().next().is_none() {
                    "split"
                } else {
                    "edit"
                };
                calls.lock().unwrap().push(kind);
                if changes.is_empty() {
                    None
                } else {
                    changes.map_pos(*pos, Assoc::After, MapMode::Simple)
                }
            }
        });
        let note = StateEffectType::new();
        let config = CollabConfig::new("a", 7).with_shared_effects(|tr| tr.effects().to_vec());
        let mut state = EditorState::with_extensions("é🦊z", collab(config)).unwrap();
        let edit = |range, text| ChangeSet::single(Change::new(range, text)).unwrap();
        state
            .update(Transaction::default().with_effects([note.of("local")]))
            .unwrap();
        state.update(Transaction::new(edit(0..0, "!"))).unwrap();
        let before = collab_state(&state).unwrap().unwrap();
        let mut base = before.synced_text().clone();
        let peer = Update::new("b", edit(0..0, "界"), base.len())
            .unwrap()
            .with_effects([mark.of("界".len())]);
        peer.apply_to(&mut base).unwrap();

        let end = base.len();
        let bad = Update::new("a", edit(end - 1..end, "?"), end).unwrap();
        assert_eq!(
            receive_updates(&state, 7, &[peer.clone(), bad]).unwrap_err(),
            CollabError::MismatchedAcknowledgement,
        );
        assert!(calls.lock().unwrap().is_empty());
        assert!(Arc::ptr_eq(
            &before,
            &collab_state(&state).unwrap().unwrap()
        ));

        let mut wire = ChangeSet::default().to_utf16_json(&base).unwrap();
        if name == "split" {
            // Keep separate unchanged sections, one per scalar in `界é🦊z`.
            *wire.as_array_mut().unwrap() = vec![1.into(), 1.into(), 2.into(), 1.into()];
        }
        let echo = Update::new(
            "a",
            ChangeSet::from_utf16_json(&wire, &base).unwrap(),
            base.len(),
        )
        .unwrap()
        .with_effects([note.of("ignore echo")]);
        let receipt = receive_updates(&state, 7, &[peer, echo]).unwrap();
        let marks = match receipt.effects() {
            [] => "-".to_owned(),
            [effect] => effect.get(&mark).unwrap().to_string(),
            _ => panic!("unexpected receipt effects"),
        };
        let (remote, history) = (receipt.is_remote(), receipt.add_to_history());
        state.update(receipt).unwrap();
        let after = collab_state(&state).unwrap().unwrap();
        let [tail] = after.sendable_updates() else {
            panic!("{name}: expected one pending tail");
        };
        assert!(std::ptr::eq(
            tail.origin().unwrap(),
            before.sendable_updates()[1].origin().unwrap()
        ));
        assert_eq!(after.synced_text(), &base);
        rows.push(format!(
            "{name}\t{}\t{marks}\t{remote}\t{history}\t{}\t{}\t{}",
            calls.lock().unwrap().join(","),
            state.text().as_str(),
            after.synced_version(),
            tail.changes().to_utf16_json(&base).unwrap(),
        ));
        state
            .update(receive_updates(&state, 9, std::slice::from_ref(tail)).unwrap())
            .unwrap();
        let final_state = collab_state(&state).unwrap().unwrap();
        assert_eq!(final_state.synced_version(), 10);
        assert_eq!(final_state.synced_text(), state.text());
        assert!(final_state.sendable_updates().is_empty());
    }
    assert_eq!(
        rows.join("\n"),
        include_str!("fixtures/collab_echo_effect_mapping.tsv").trim_end()
    );
}
