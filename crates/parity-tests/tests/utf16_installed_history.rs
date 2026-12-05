use codemirror_rs::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Text, TextInput, TransactionPlan,
    history::{HISTORY_FIELD, InstalledHistoryConfig, installed_history, undo},
};

#[test]
fn the_facade_installs_and_replays_lossless_history() {
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(1, 1),
        installed_history(InstalledHistoryConfig::default()),
    )
    .unwrap();
    let inserted = Text::from_lines(&[&[0xdc00]]).unwrap();
    let plan = TransactionPlan::new(ChangeSet::of(1, [Change::new(1..1, inserted)]).unwrap());
    let state = plan.apply(&state).unwrap().state;
    let history = state.field(&HISTORY_FIELD).unwrap().unwrap();
    assert_eq!(history.undo_depth(), 1);
    let restored = undo(&state).unwrap().unwrap().apply().unwrap().state;
    assert_eq!(restored.text().to_units(), [0xd800]);
    assert_eq!(
        restored
            .field(&HISTORY_FIELD)
            .unwrap()
            .unwrap()
            .redo_depth(),
        1
    );
}
