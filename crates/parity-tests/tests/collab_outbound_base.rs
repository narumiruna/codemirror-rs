//! Keep outbound wire lengths tied to each update's authority base.

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditError, EditorState, MapMode, SerializationError, StateEffectType,
    Text, Transaction,
    collab::{CollabConfig, Update, collab, rebase_updates, receive_updates, sendable_updates},
};
use serde_json::{Value, json};

#[test]
fn wire_base_is_checked_for_queued_and_rebased_updates() {
    let mark = StateEffectType::new();
    let mut state = EditorState::with_extensions(
        "é🦊a",
        collab(CollabConfig::new("a", 7).with_shared_effects(|tr| tr.effects().to_vec())),
    )
    .unwrap();
    let end = state.text().len();
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(end..end, "λ")).unwrap(),
        ))
        .unwrap();
    state
        .update(Transaction::default().with_effects([mark.of("local mark")]))
        .unwrap();
    let queue = sendable_updates(&state).unwrap();
    let peer = [Update::new(
        "b",
        ChangeSet::single(Change::new(0..0, "猫")).unwrap(),
        end,
    )
    .unwrap()];
    let rebased = rebase_updates(&queue, &peer).unwrap();
    state
        .update(receive_updates(&state, 7, &peer).unwrap())
        .unwrap();
    let received = sendable_updates(&state).unwrap();
    assert_eq!((queue.len(), rebased.len(), received.len()), (2, 2, 2));
    let cases = include_str!("fixtures/collab_outbound_base.jsonl");
    assert_eq!(cases.lines().count(), 6);
    for (line, update) in cases
        .lines()
        .zip(queue.iter().chain(&rebased).chain(&received))
    {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let mut base = Text::new(case["base"].as_str().unwrap());
        let wrong_base = Text::new(case["wrongBase"].as_str().unwrap());
        assert_eq!(update.client_id(), case["client"], "{name}");
        assert_eq!(
            update.checked_changes(&wrong_base),
            Err(EditError::MismatchedLength),
            "{name}"
        );
        let changes = update.changes();
        assert_eq!(
            changes.to_utf16_json(&wrong_base),
            Err(SerializationError::Edit(EditError::MismatchedLength)),
            "{name}"
        );
        assert_eq!(
            changes.to_json(wrong_base.len()),
            Err(SerializationError::Edit(EditError::MismatchedLength)),
            "{name}"
        );
        assert!(std::ptr::eq(
            changes,
            update.checked_changes(&base).unwrap()
        ));
        assert_eq!(
            changes.to_utf16_json(&base).unwrap(),
            case["wire"],
            "{name}"
        );
        changes.apply_to(&mut base).unwrap();
        assert_eq!(base.as_str(), case["result"], "{name}");
        assert_eq!(update.origin().is_some(), case["hasOrigin"], "{name}");
        assert_eq!(
            json!(
                update
                    .effects()
                    .iter()
                    .filter_map(|effect| effect.get(&mark))
                    .collect::<Vec<_>>()
            ),
            case["effects"],
            "{name}"
        );
    }
}

#[test]
fn direct_update_changes_check_base_length_and_scalar_boundaries() {
    let changes = ChangeSet::single(Change::new(1..2, "x")).unwrap();
    let update = Update::new("a", changes, 3).unwrap();
    let changes = update.changes();
    assert_eq!(changes.desc(4), Err(EditError::MismatchedLength));
    assert_eq!(
        changes.map_pos_mode(3, Assoc::After, MapMode::Simple),
        Some(3)
    );
    assert_eq!(changes.map_pos_mode(4, Assoc::After, MapMode::Simple), None);
    let mut wrong_base = Text::new("abcd");
    assert_eq!(
        changes.apply_to(&mut wrong_base),
        Err(EditError::MismatchedLength)
    );
    assert_eq!(wrong_base.as_str(), "abcd");
    assert!(update.checked_changes(&Text::new("abc")).is_ok());
    assert_eq!(
        changes.to_utf16_json(&Text::new("éa")),
        Err(EditError::InvalidRange.into())
    );
    assert_eq!(
        update.checked_changes(&Text::new("éa")),
        Err(EditError::InvalidRange)
    );
    // Length and valid edit boundaries do not identify a document.
    assert_eq!(
        changes.to_utf16_json(&Text::new("123")).unwrap(),
        json!([1, [1, "x"], 1])
    );
}

#[test]
fn binding_preserves_wire_sections_and_update_equality() {
    let base = Text::new("a😀éz\n");
    let wire = json!([1, [2], [1], 1, 1]);
    let decoded = ChangeSet::from_utf16_json(&wire, &base).unwrap();
    let split = Update::new("a", decoded.clone(), base.len()).unwrap();
    assert_eq!(split.changes(), &decoded);
    assert_eq!(split.changes().to_utf16_json(&base).unwrap(), wire);
    assert_eq!(
        Update::new("a", decoded, base.len() + 1),
        Err(EditError::MismatchedLength)
    );

    let raw = ChangeSet::single(Change::new(1..7, "")).unwrap();
    let ordinary = Update::new("a", raw.clone(), base.len()).unwrap();
    let decoded = ChangeSet::from_utf16_json(&json!([1, [3], 2]), &base).unwrap();
    let same = Update::new("a", decoded, base.len()).unwrap();
    assert_eq!(ordinary, same);
    assert_ne!(ordinary, split);
    assert_ne!(ordinary, Update::new("a", raw, base.len() + 1).unwrap());
}
