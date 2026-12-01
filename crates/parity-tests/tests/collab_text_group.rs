use std::{ptr, sync::Arc, time::UNIX_EPOCH};

use codemirror_rs::{
    Change, ChangeSet, ConfigurationError, EditError, EditorSelection, EditorState,
    StateEffectType, Text, Transaction,
    collab::{
        CollabConfig, CollabError, Update, collab, get_synced_version, prepare_text_update_group,
        receive_updates, sendable_updates,
    },
    view::EditorView,
};
use serde_json::{Value, json};

fn edit(range: std::ops::Range<usize>, insert: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(range, insert)).unwrap())
}

#[test]
fn composition_receipt_replaces_only_the_locally_held_suffix() {
    let mut view: EditorView<()> = EditorView::new(
        EditorState::with_extensions("名😀", collab(CollabConfig::new("a", 3))).unwrap(),
    );
    let at = view.state().text().len();
    view.update(edit(at..at, "a"), (), |_| (None, ())).unwrap();
    let checkpoint = view.state().clone();
    assert!(
        prepare_text_update_group(&checkpoint, &checkpoint)
            .unwrap()
            .is_none()
    );
    let prefix = sendable_updates(&checkpoint).unwrap();
    let at = checkpoint.text().len();
    view.start_group();
    view.update(edit(at..at, "ni"), (), |_| (None, ())).unwrap();
    view.update(edit(at..at + 2, "你好"), (), |_| (None, ()))
        .unwrap();
    view.end_group();
    let (receipt, grouped) = prepare_text_update_group(&checkpoint, view.state())
        .unwrap()
        .unwrap();
    assert!(grouped.changes().eq([(&(at..at), "你好")]));
    assert!(receipt.changes().is_empty());
    let selection = view.state().selection().clone();
    let old_pending = sendable_updates(view.state()).unwrap();
    assert_eq!(old_pending.len(), 3);
    let revision = view.revision();
    view.update(receipt, (), |_| (None, ())).unwrap();
    assert_eq!(view.revision(), revision);
    assert_eq!(view.undo_depth(), 2);
    assert_eq!(view.state().selection(), &selection);
    let grouped_updates = sendable_updates(view.state()).unwrap();
    assert_eq!(grouped_updates.len(), 2);
    assert_eq!(grouped_updates[0], prefix[0]);
    assert!(std::ptr::eq(
        grouped_updates[0].origin_context().unwrap(),
        prefix[0].origin_context().unwrap()
    ));
    let origin = grouped_updates[1].origin_context().unwrap();
    assert_eq!(origin.start_state().unwrap().text().as_str(), "名😀a");
    assert_eq!(origin.state().unwrap().text().as_str(), "名😀a你好");
    let start = origin.start_collab_state().unwrap();
    let result = origin.collab_state().unwrap();
    assert_eq!(start.sendable_updates().unwrap(), prefix);
    let historical_queue = result.sendable_updates().unwrap();
    assert_eq!(historical_queue.len(), grouped_updates.len());
    assert_eq!(historical_queue, grouped_updates);
    for (saved, live) in historical_queue.iter().zip(&grouped_updates) {
        assert!(ptr::eq(
            saved.origin_context().unwrap(),
            live.origin_context().unwrap()
        ));
    }
    assert_eq!(start.synced_version(), Ok(3));
    assert_eq!(result.synced_version(), Ok(3));
    assert_eq!(
        origin.transaction().user_event(),
        Some("input.type.compose")
    );
    assert_eq!(get_synced_version(view.state()).unwrap(), 3);
    let acknowledge = receive_updates(view.state(), 3, &grouped_updates).unwrap();
    view.update(acknowledge, (), |_| (None, ())).unwrap();
    assert_eq!(get_synced_version(view.state()).unwrap(), 5);
    assert!(sendable_updates(view.state()).unwrap().is_empty());
    assert_eq!(view.undo(), Some(()));
    assert_eq!(view.state().text().as_str(), "名😀a");
    assert_eq!(view.redo(), Some(()));
    assert_eq!(view.state().text().as_str(), "名😀a你好");
}

#[test]
fn grouped_origin_keeps_commit_time_and_queue_through_rebase_and_acknowledgement() {
    let start = EditorState::with_extensions("é🦊a", collab(CollabConfig::new("a", 7))).unwrap();
    let mut state = start.clone();
    let mut authority = start.text().clone();
    let at = authority.len();
    let provisional_effect = StateEffectType::new();
    let private_payload = Arc::new(());
    let private_payload_ref = Arc::downgrade(&private_payload);
    state
        .update(
            edit(at..at, "ni")
                .with_time(11)
                .with_effects([provisional_effect.of(private_payload)]),
        )
        .unwrap();
    assert!(private_payload_ref.upgrade().is_some());
    state
        .update(edit(at..at + 2, "你好").with_time(12))
        .unwrap();
    let now = || u64::try_from(UNIX_EPOCH.elapsed().unwrap().as_millis()).unwrap();
    let before = now();
    let (group, _) = prepare_text_update_group(&start, &state).unwrap().unwrap();
    let after = now();
    state.update(group).unwrap();
    let grouped = sendable_updates(&state).unwrap();
    let origin = grouped[0].origin_context().unwrap();
    let time = origin.transaction().time();
    assert!(
        time.is_some_and(|time| (before..=after).contains(&time)),
        "grouped origin time: {time:?}"
    );

    let pending = |updates: Vec<Update>, authority: &Text| {
        updates
            .iter()
            .map(|update| {
                let mapped_origin = update.origin_context().unwrap();
                assert!(
                    ptr::eq(origin, mapped_origin),
                    "expected the committed origin"
                );
                assert_eq!(mapped_origin.transaction().time(), time);
                json!({"client": update.client_id(),
                    "changes": update.changes().to_utf16_json(authority).unwrap(),
                    "timed": mapped_origin.transaction().time().is_some(),
                    "event": mapped_origin.transaction().user_event()})
            })
            .collect::<Vec<_>>()
    };
    let snapshot = |name, state: &EditorState, authority: &Text| {
        json!({"name": name, "doc": state.text().as_str(),
            "version": get_synced_version(state).unwrap(),
            "pending": pending(sendable_updates(state).unwrap(), authority)})
    };
    let local = snapshot("grouped local edit", &state, &authority);
    let peer = Update::new("b", edit(0..0, "🙂").changes().clone(), at).unwrap();
    peer.apply_to(&mut authority).unwrap();
    let receipt = receive_updates(&state, 7, &[peer]).unwrap();
    state.update(receipt).unwrap();
    let rebased = snapshot("rebased group", &state, &authority);

    let at = authority.len();
    let wrong = Update::new("a", edit(at..at, "你坏").changes().clone(), at).unwrap();
    let echo = sendable_updates(&state).unwrap();
    assert!(matches!(
        receive_updates(&state, 8, &[wrong]),
        Err(CollabError::MismatchedAcknowledgement)
    ));
    assert_eq!(sendable_updates(&state).unwrap(), echo);
    assert_eq!(snapshot("rebased group", &state, &authority), rebased);
    echo[0].apply_to(&mut authority).unwrap();
    let receipt = receive_updates(&state, 8, &echo).unwrap();
    state.update(receipt).unwrap();
    assert_eq!(state.text(), &authority);
    let acknowledged = snapshot("acknowledged group", &state, &authority);
    drop(echo);
    drop(state);
    let before = origin.start_collab_state().unwrap();
    let after = origin.collab_state().unwrap();
    let base = origin.start_text();
    let retained = json!({"name": "retained origin",
        "start": {"doc": base.as_str(), "version": before.synced_version().unwrap(),
            "pending": pending(before.sendable_updates().unwrap(), base)},
        "result": {"doc": origin.new_text().as_str(), "version": after.synced_version().unwrap(),
            "pending": pending(after.sendable_updates().unwrap(), base)},
    });
    let expected: Vec<Value> = include_str!("fixtures/collab_text_group_origin.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        [local, rebased, acknowledged, retained],
        expected.as_slice()
    );
    assert!(private_payload_ref.upgrade().is_none());
}

#[test]
fn canceled_composition_drops_its_suffix_without_advancing_the_authority_version() {
    let mut state =
        EditorState::with_extensions("test", collab(CollabConfig::new("a", 3))).unwrap();
    let checkpoint = state.clone();
    state.update(edit(0..0, "👀")).unwrap();
    state.update(edit(0.."👀".len(), "")).unwrap();
    let (receipt, grouped) = prepare_text_update_group(&checkpoint, &state)
        .unwrap()
        .unwrap();
    assert!(grouped.is_empty());
    assert_eq!(sendable_updates(&state).unwrap().len(), 2);
    state.update(receipt).unwrap();
    assert_eq!(state.text(), checkpoint.text());
    assert!(sendable_updates(&state).unwrap().is_empty());
    assert_eq!(get_synced_version(&state).unwrap(), 3);
}

#[test]
fn text_group_rejects_a_changed_base_stale_receipt_and_shared_effects() {
    let mut state = EditorState::with_extensions("abc", collab(CollabConfig::new("a", 3))).unwrap();
    let checkpoint = state.clone();
    state.update(edit(1..1, "字")).unwrap();
    let (receipt, _) = prepare_text_update_group(&checkpoint, &state)
        .unwrap()
        .unwrap();
    let mut same_length = state.clone();
    same_length.update(edit(0..1, "x")).unwrap();
    assert_eq!(
        same_length.update(receipt.clone()),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    );
    state.update(edit(0..0, "x")).unwrap();
    assert_eq!(state.update(receipt), Err(EditError::MismatchedLength));
    let accepted =
        Update::new("b", ChangeSet::single(Change::new(3..3, "🙂")).unwrap(), 3).unwrap();
    state
        .update(receive_updates(&state, 3, &[accepted]).unwrap())
        .unwrap();
    assert!(matches!(
        prepare_text_update_group(&checkpoint, &state),
        Err(CollabError::StateMismatch)
    ));

    let mut reset = EditorState::with_extensions("abc", collab(CollabConfig::new("a", 3))).unwrap();
    reset.update(edit(0..0, "new session")).unwrap();
    assert!(matches!(
        prepare_text_update_group(&checkpoint, &reset),
        Err(CollabError::StateMismatch)
    ));

    let shared = StateEffectType::<bool>::new();
    let install = collab(CollabConfig::new("a", 3).with_shared_effects({
        let shared = shared.clone();
        move |transaction| {
            transaction
                .effects()
                .iter()
                .filter(|effect| effect.get(&shared).is_some())
                .cloned()
                .collect()
        }
    }));
    let mut state = EditorState::with_extensions("abc", install).unwrap();
    let checkpoint = state.clone();
    state
        .update(
            Transaction::default()
                .with_selection(EditorSelection::single(1, 1))
                .with_effects([shared.of(true)]),
        )
        .unwrap();
    assert!(matches!(
        prepare_text_update_group(&checkpoint, &state),
        Err(CollabError::SharedEffectsInTextGroup)
    ));
    assert_eq!(sendable_updates(&state).unwrap().len(), 1);
}
