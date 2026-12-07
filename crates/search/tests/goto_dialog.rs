use codemirror_search::{OpenGotoLine, open_goto_line};
use codemirror_state::{Change, ChangeSet, EditorSelection, EditorState, Transaction};
use codemirror_view::view::panels::{DialogContent, get_dialog};

#[test]
fn reselect_existing_prompt_and_finish_only_the_matching_opening() {
    let mut state = EditorState::new("one\ntwo\nthree");
    state
        .update(Transaction::default().with_selection(EditorSelection::single(5, 5)))
        .unwrap();
    let OpenGotoLine::Open(first, tx) = open_goto_line(&state) else {
        panic!("not open")
    };
    state.update(tx).unwrap();
    assert!(matches!(open_goto_line(&state),OpenGotoLine::SelectInput(id) if id==first.id()));
    let dialog = get_dialog(&state, "cm-goto-line").unwrap();
    let DialogContent::Prompt {
        input: Some(input), ..
    } = &dialog.config().content
    else {
        panic!("not prompt")
    };
    assert_eq!(input.value, "2");
    state
        .update(Transaction::default().with_selection(EditorSelection::single(0, 0)))
        .unwrap();
    state
        .update(first.finish(&state, Some("+1:1")).unwrap())
        .unwrap();
    assert_eq!(state.selection().main().head(), 9);
    assert!(first.finish(&state, None).is_none());
    let OpenGotoLine::Open(next, tx) = open_goto_line(&state) else {
        panic!("not open")
    };
    state.update(tx).unwrap();
    assert!(first.finish(&state, None).is_none());
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(0..state.text().len(), "x")).unwrap(),
        ))
        .unwrap();
    let before = state.selection().clone();
    state
        .update(next.finish(&state, Some("2:8")).unwrap())
        .unwrap();
    assert_eq!(state.selection(), &before);
    assert!(get_dialog(&state, "cm-goto-line").is_none());
}
