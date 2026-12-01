use std::sync::{Arc, Mutex};

use codemirror_collab::{CollabConfig, Update, collab, collab_state, receive_updates};
use codemirror_state::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, StateEffectType, Transaction,
};

#[test]
fn no_publication_reuses_the_configured_collab_field() {
    let first = StateEffectType::new();
    let second = StateEffectType::new();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let policy = |label, effect: StateEffectType<i32>| {
        let calls = calls.clone();
        CollabConfig::new("a", 7).with_shared_effects(move |tr| {
            calls.lock().unwrap().push(label);
            tr.effects()
                .iter()
                .filter(|item| item.get(&effect).is_some())
                .cloned()
                .collect()
        })
    };
    let old = policy("old", first.clone());
    let new = policy("new", second.clone());
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions("é🦊x", slot.of(collab(old.clone()))).unwrap();
    let mut snapshots = Vec::new();
    for row in include_str!("fixtures/collab_field_identity.tsv").lines() {
        let [name, reuse, pending, version, text, hook] =
            row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let before = collab_state(&state).unwrap().unwrap();
        let reconfigure =
            |config| Transaction::default().with_effects([slot.reconfigure(collab(config))]);
        let receipt = |updates| receive_updates(&state, before.synced_version(), updates).unwrap();
        let tr = match name {
            "selection" => Transaction::default().with_selection(EditorSelection::single(2, 2)),
            "unshared effect" | "new shared effect" => {
                Transaction::default().with_effects([second.of(1)])
            }
            "start version" => reconfigure(old.clone().with_start_version(99)),
            "shared effect" => Transaction::default().with_effects([first.of(1)]),
            "peer edit" => receipt(&[Update::new(
                "b",
                ChangeSet::single(Change::new(2..2, "猫")).unwrap(),
                state.text().len(),
            )
            .unwrap()]),
            "echo" => receipt(before.sendable_updates()),
            "empty receipt" => receipt(&[]),
            "share policy" => reconfigure(new.clone().with_start_version(99)),
            "selection after change" => {
                Transaction::default().with_selection(EditorSelection::single(0, 0))
            }
            _ => panic!("unknown step: {name}"),
        };
        state.update(tr).unwrap();
        let after = collab_state(&state).unwrap().unwrap();
        // Unlike the upstream field, a native Collab snapshot stores the
        // active sharing policy. A policy change requires a new snapshot.
        snapshots.push((
            name,
            Arc::ptr_eq(&before, &after),
            reuse == "true" && name != "share policy",
        ));
        assert_eq!(after.client_id(), "a", "{name}");
        assert_eq!(
            after.sendable_updates().len(),
            pending.parse::<usize>().unwrap(),
            "{name}"
        );
        assert_eq!(
            after.synced_version(),
            version.parse::<usize>().unwrap(),
            "{name}"
        );
        assert_eq!(state.text().as_str(), text, "{name}");
        let expected = if hook == "-" { &[][..] } else { &[hook] };
        assert_eq!(
            std::mem::take(&mut *calls.lock().unwrap()),
            expected,
            "{name}"
        );
    }
    let mismatches = snapshots
        .iter()
        .filter(|(_, actual, expected)| actual != expected)
        .collect::<Vec<_>>();
    assert!(
        mismatches.is_empty(),
        "incorrect field identity (step, actual, expected): {mismatches:?}"
    );
}
