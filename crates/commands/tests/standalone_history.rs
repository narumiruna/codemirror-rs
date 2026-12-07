use codemirror_commands::utf16::history;
use codemirror_history::utf16::{redo_depth, undo_depth};
use codemirror_state::utf16::{
    ChangeSet, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::{
    EditorView,
    events::{HistoryInput, HostEvent},
};

#[test]
fn standalone_history_installs_the_input_handler_not_just_the_field() {
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[97]),
        EditorSelection::single(0, 0),
        history(Default::default()),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let change = ChangeSet::from_json(r#"[1,[0,"x"]]"#).unwrap();
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&change)),
        ..Default::default()
    }])
    .unwrap();
    for (op, doc, undo, redo, accepted) in [
        (HistoryInput::Undo, "a", 0, 1, true),
        (HistoryInput::Undo, "a", 0, 1, false),
        (HistoryInput::Redo, "ax", 1, 0, true),
    ] {
        let mut event = HostEvent::new("beforeinput", &op, true, false);
        assert_eq!(view.run_host_event(&mut event, |_| false), accepted);
        assert!(event.default_prevented());
        assert_eq!(
            view.state().text().to_units(),
            doc.encode_utf16().collect::<Vec<_>>()
        );
        assert_eq!(
            (
                undo_depth(view.state()).unwrap(),
                redo_depth(view.state()).unwrap()
            ),
            (undo, redo)
        );
    }
}
