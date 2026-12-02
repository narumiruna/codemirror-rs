use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

use codemirror_collab::{
    CollabConfig, CollabError, Update, collab, collab_state, receive_updates, sendable_updates,
};
use codemirror_state::{
    Change, ChangeSet, ConfigurationError, EditError, EditorState, Extension, StateField, Text,
    Transaction,
};

#[test]
fn changed_replacement_bytes_are_rejected_before_updating_fields() {
    replay("replacement");
}

#[test]
fn changed_split_insertion_bytes_are_rejected_before_reconfiguring_fields() {
    replay("split insert and delete");
}

#[test]
fn a_receipt_cannot_change_line_markers_without_changing_bytes() {
    let updates = Arc::new(AtomicUsize::new(0));
    let observer = StateField::new(|_| Ok(()), {
        let updates = updates.clone();
        move |_, _| {
            updates.fetch_add(1, Relaxed);
            Ok(())
        }
    });
    let mut state = EditorState::with_extensions(
        "",
        Extension::group([observer.extension(), collab(CollabConfig::new("local", 0))]),
    )
    .unwrap();
    let literal = ChangeSet::single(Change::from_text(0..0, Text::from_lines(&["a\nb"]))).unwrap();
    let actual = Update::new("peer", literal, 0).unwrap();
    let receipt = receive_updates(&state, 0, &[actual]).unwrap();
    let ordinary = ChangeSet::single(Change::new(0..0, "a\nb")).unwrap();
    assert_eq!(
        receipt.changes().changes().collect::<Vec<_>>(),
        ordinary.changes().collect::<Vec<_>>()
    );
    assert_eq!(
        state.update(receipt.clone().with_changes(ordinary)),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    );
    assert_eq!(updates.load(Relaxed), 0);
    assert!(state.text().is_empty());

    state.update(receipt).unwrap();
    assert_eq!(state.text().to_lines(), ["a\nb"]);
    assert_eq!(updates.load(Relaxed), 1);
}

#[test]
fn a_full_echo_must_match_inserted_line_markers_on_the_wire() {
    let mut state =
        EditorState::with_extensions("", collab(CollabConfig::new("local", 0))).unwrap();
    let literal = ChangeSet::single(Change::from_text(0..0, Text::from_lines(&["a\nb"]))).unwrap();
    state.update(Transaction::new(literal)).unwrap();
    let ordinary = ChangeSet::single(Change::new(0..0, "a\nb")).unwrap();
    let wrong = Update::new("local", ordinary, 0).unwrap();
    assert!(matches!(
        receive_updates(&state, 0, &[wrong]),
        Err(CollabError::MismatchedAcknowledgement)
    ));
    let own = sendable_updates(&state).unwrap();
    state
        .update(receive_updates(&state, 0, &own).unwrap())
        .unwrap();
    assert_eq!(state.text().to_lines(), ["a\nb"]);
    assert!(sendable_updates(&state).unwrap().is_empty());
}

fn replay(case: &str) {
    let row = include_str!("fixtures/collab_receipt_bytes.tsv")
        .lines()
        .find(|row| row.split('\t').next() == Some(case))
        .unwrap();
    let [_, text, version, updates, creates] =
        row.split('\t').collect::<Vec<_>>().try_into().unwrap();
    let observed_updates = Arc::new(AtomicUsize::new(0));
    let observed_creates = Arc::new(AtomicUsize::new(0));
    let observer = StateField::new(|_| Ok(()), {
        let count = observed_updates.clone();
        move |_, _| {
            count.fetch_add(1, Relaxed);
            Ok(())
        }
    });
    let added = StateField::new(
        {
            let count = observed_creates.clone();
            move |_| {
                count.fetch_add(1, Relaxed);
                Ok(())
            }
        },
        |_, _| Ok(()),
    );
    let mut state = EditorState::with_extensions(
        "é🦊x",
        Extension::group([observer.extension(), collab(CollabConfig::new("a", 7))]),
    )
    .unwrap();
    let before = collab_state(&state).unwrap().unwrap();
    let length = state.text().len();
    let split = case == "split insert and delete";
    let changes = |insert| {
        if split {
            ChangeSet::new(vec![
                Change::new(2..2, "é"),
                Change::new(2..2, insert),
                Change::new(2..6, ""),
            ])
        } else {
            ChangeSet::single(Change::new(0..2, insert))
        }
        .unwrap()
    };
    let update = Update::new("b", changes("猫"), length)
        .unwrap()
        .with_effects(split.then(|| added.extension().append()));
    let receipt = receive_updates(&state, 7, &[update]).unwrap();
    let altered = receipt.clone().with_changes(changes("犬"));
    assert_eq!(
        altered.changes().desc(length),
        receipt.changes().desc(length)
    );
    assert_eq!(
        state.update(altered),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    );
    assert_eq!(state.text().as_str(), "é🦊x");
    assert!(Arc::ptr_eq(
        &before,
        &collab_state(&state).unwrap().unwrap()
    ));
    assert_eq!(
        (
            observed_updates.load(Relaxed),
            observed_creates.load(Relaxed)
        ),
        (0, 0),
        "invalid receipt must not run field callbacks"
    );

    state.update(receipt).unwrap();
    let after = collab_state(&state).unwrap().unwrap();
    assert_eq!(state.text().as_str(), text);
    assert_eq!(after.synced_version(), version.parse::<usize>().unwrap());
    assert_eq!(
        observed_updates.load(Relaxed),
        updates.parse::<usize>().unwrap()
    );
    assert_eq!(
        observed_creates.load(Relaxed),
        creates.parse::<usize>().unwrap()
    );
}
