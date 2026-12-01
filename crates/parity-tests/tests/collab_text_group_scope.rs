use codemirror_rs::{
    Change, ChangeSet, EditError, EditorState, Text, Transaction,
    collab::{
        CollabConfig, collab, get_synced_version, prepare_text_update_group, sendable_updates,
    },
};
use serde_json::{Value, json};

#[test]
fn committed_group_receipt_requires_the_result_length() {
    check_group("commit", "你好");
}

#[test]
fn canceled_group_identity_requires_the_checkpoint_length() {
    check_group("cancel", "");
}

fn check_group(name: &str, replacement: &str) {
    let expected = include_str!("fixtures/collab_text_group_scope.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|case| case["name"] == name)
        .unwrap();
    let source = Text::new("é🦊");
    let mut state =
        EditorState::with_extensions(source.as_str(), collab(CollabConfig::new("a", 7))).unwrap();
    let edit = |range, text| Transaction::new(ChangeSet::single(Change::new(range, text)).unwrap());
    state
        .update(edit(source.len()..source.len(), "猫"))
        .unwrap();
    let checkpoint = state.clone();
    state.update(edit(0..0, "ni")).unwrap();
    state.update(edit(0..2, replacement)).unwrap();

    let (receipt, grouped) = prepare_text_update_group(&checkpoint, &state)
        .unwrap()
        .unwrap();
    assert_eq!(grouped.check(&source), Err(EditError::MismatchedLength));
    assert_eq!(
        receipt.changes().check(&source),
        Err(EditError::MismatchedLength)
    );
    if !replacement.is_empty() {
        assert_eq!(
            grouped.check(state.text()),
            Err(EditError::MismatchedLength)
        );
        assert_eq!(
            receipt.changes().check(checkpoint.text()),
            Err(EditError::MismatchedLength)
        );
    }
    let grouped_wire = grouped.to_utf16_json(checkpoint.text()).unwrap();
    let receipt_wire = receipt.changes().to_utf16_json(state.text()).unwrap();
    let mut result = checkpoint.text().clone();
    grouped.apply_to(&mut result).unwrap();
    assert_eq!(state.text(), &result);
    state.update(receipt).unwrap();
    assert_eq!(state.text(), &result);

    let mut authority = source;
    let pending = sendable_updates(&state)
        .unwrap()
        .iter()
        .map(|update| {
            let wire = update.changes().to_utf16_json(&authority).unwrap();
            update.apply_to(&mut authority).unwrap();
            wire
        })
        .collect::<Vec<_>>();
    assert_eq!(state.text(), &authority);
    assert_eq!(
        json!({"name": name, "doc": state.text().as_str(), "grouped": grouped_wire,
        "receipt": receipt_wire, "pending": pending, "version": get_synced_version(&state).unwrap()}),
        expected
    );
}
