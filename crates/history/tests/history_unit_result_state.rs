use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

use codemirror_history::utf16::History;
use codemirror_state::EditError;
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, StateConfig, StateField, StateFieldOptions,
    TextInput, TransactionChanges, TransactionExtension, TransactionSpec,
};

#[test]
fn a_prepared_edit_requires_the_current_snapshot_and_keeps_its_result() {
    let updates = Arc::new(AtomicUsize::new(0));
    let field = StateField::new(|_| Ok(()), {
        let updates = updates.clone();
        move |_, _| {
            updates.fetch_add(1, Relaxed);
            Ok(())
        }
    });
    let units = [0xd83d, 0xde00];
    let state = || {
        EditorState::new_with_config(
            TextInput::Units(&units),
            EditorSelection::single(1, 1),
            StateConfig::default().with_field(&field),
        )
        .unwrap()
    };
    let start = state();
    let mut history = History::new(start.clone());
    let other = state();
    let changes = [ChangeSpec {
        range: 1..2,
        insert: TextInput::Units(&[]),
    }];
    let specs = [TransactionSpec {
        changes: Some(TransactionChanges::Specs(&changes)),
        ..TransactionSpec::default()
    }];
    assert!(matches!(
        history.apply_prepared(other.prepare_transaction(&specs).unwrap()),
        Err(EditError::MismatchedSnapshot)
    ));
    assert_eq!(updates.load(Relaxed), 0);
    assert_eq!(history.undo_depth(), 0);
    assert!(history.state().same_snapshot(&start));
    let prepared = start.prepare_transaction(&specs).unwrap();
    let result = prepared.state().unwrap().clone();
    history.apply_prepared(prepared).unwrap();
    assert_eq!(updates.load(Relaxed), 1);
    assert!(history.state().same_snapshot(&result));
    assert_eq!(history.state().text().to_units(), [0xd83d]);
    assert_eq!(history.undo_depth(), 1);
    history.undo_transaction().unwrap().unwrap();
    assert_eq!(history.state().text().to_units(), units);
}

#[test]
fn dispatch_and_replay_reuse_only_the_final_candidate() {
    for explicit_empty in [false, true] {
        replay(explicit_empty);
    }
}

fn replay(explicit_empty: bool) {
    let updates = Arc::new(AtomicUsize::new(0));
    let notifications = Arc::new(AtomicUsize::new(0));
    let field = StateField::define(
        |_| Ok(0),
        {
            let updates = updates.clone();
            move |_, _| Ok(updates.fetch_add(1, Relaxed) + 1)
        },
        StateFieldOptions::default().after_update({
            let notifications = notifications.clone();
            move |_, _, _, _| {
                notifications.fetch_add(1, Relaxed);
                Ok(())
            }
        }),
    );
    let observed = Arc::new(Mutex::new(Vec::new()));
    let reader = field.reader();
    let config = StateConfig::default()
        .with_field(&field)
        .with_optional_candidate_extender({
            let observed = observed.clone();
            move |candidate| {
                observed
                    .lock()
                    .unwrap()
                    .push(candidate.state()?.field(&reader)?.unwrap());
                Ok(explicit_empty.then(TransactionExtension::default))
            }
        });
    let units = [0xd83d, 0xde00, 0x78];
    let state = EditorState::new_with_config(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        config,
    )
    .unwrap();
    let mut history = History::new(state);
    let verify = |history: &History, count| {
        assert_eq!(
            updates.load(Relaxed),
            count * (1 + usize::from(explicit_empty))
        );
        assert_eq!(notifications.load(Relaxed), count);
        let observed = observed.lock().unwrap();
        assert_eq!(observed.len(), count);
        assert_eq!(
            Arc::ptr_eq(
                &observed[count - 1],
                &history.state().field(&reader).unwrap().unwrap()
            ),
            !explicit_empty
        );
    };

    let changes = [ChangeSpec {
        range: 1..2,
        insert: TextInput::Units(&[]),
    }];
    history
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&changes)),
            selection: Some(&EditorSelection::single(1, 1)),
            user_event: Some("delete"),
            ..TransactionSpec::default()
        }])
        .unwrap();
    assert_eq!(history.state().text().to_units(), [0xd83d, 0x78]);
    verify(&history, 1);
    history.undo_transaction().unwrap().unwrap();
    assert_eq!(history.state().text().to_units(), units);
    verify(&history, 2);
    history.redo_transaction().unwrap().unwrap();
    assert_eq!(history.state().text().to_units(), [0xd83d, 0x78]);
    verify(&history, 3);
    let before_selection = history.state().selection().clone();
    history
        .dispatch(&[TransactionSpec {
            selection: Some(&EditorSelection::single(2, 2)),
            user_event: Some("select"),
            ..TransactionSpec::default()
        }])
        .unwrap();
    verify(&history, 4);
    history.undo_selection_transaction().unwrap().unwrap();
    assert_eq!(history.state().selection(), &before_selection);
    verify(&history, 5);
    history.redo_selection_transaction().unwrap().unwrap();
    assert_eq!(history.state().selection().main().head(), 2);
    verify(&history, 6);
}
