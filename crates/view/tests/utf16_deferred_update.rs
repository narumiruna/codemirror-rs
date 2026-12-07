use std::cell::RefCell;

use codemirror_state::utf16::{
    EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
};
use codemirror_view::view::utf16::{
    EditorView, TransactionStep, ViewException, exception_sink, update_listener,
};

thread_local! {
    static VIEW: RefCell<Option<EditorView>> = const { RefCell::new(None) };
    static EVENTS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}
fn event(name: &'static str) {
    EVENTS.with_borrow_mut(|e| e.push(name));
}
fn current() -> EditorState {
    VIEW.with_borrow(|v| v.as_ref().unwrap().state().clone())
}

#[test]
fn a_foreign_prefix_or_stale_candidate_never_enters_the_commit_phase() {
    let state = || {
        EditorState::new_with_extensions(
            TextInput::Units(&[65]),
            EditorSelection::single(0, 0),
            Extension::default(),
        )
        .unwrap()
    };
    let start = state();
    let foreign = state();
    let view = RefCell::new(EditorView::new(start.clone()));
    let step = TransactionStep::apply(foreign.prepare_transaction(&[]).unwrap()).unwrap();
    let end = step.transaction().state.clone();
    let err = EditorView::update_candidate_deferred(
        &view,
        vec![step],
        end.prepare_transaction(&[]).unwrap(),
        |_| panic!("foreign chain"),
    )
    .unwrap_err();
    assert_eq!(err, codemirror_state::EditError::MismatchedSnapshot);
    let step = TransactionStep::apply(start.prepare_transaction(&[]).unwrap()).unwrap();
    view.borrow_mut()
        .dispatch(&[TransactionSpec::default()])
        .unwrap();
    let live = view.borrow().state().clone();
    assert_eq!(
        view.borrow_mut().update([step]).unwrap_err(),
        codemirror_state::EditError::MismatchedSnapshot
    );
    assert_eq!(
        EditorView::update_candidate_deferred(
            &view,
            vec![],
            start.prepare_transaction(&[]).unwrap(),
            |_| panic!("stale candidate")
        )
        .unwrap_err(),
        codemirror_state::EditError::MismatchedSnapshot
    );
    assert!(live.same_snapshot(view.borrow().state()));
}

#[test]
fn notification_uses_accepted_listeners_and_the_live_exception_sink() {
    let replacement = Extension::group([
        update_listener(|_| {
            event("nested");
            Ok(())
        }),
        exception_sink(|_| event("new sink")),
    ]);
    let initial = Extension::group([
        update_listener(move |u| {
            assert!(current().same_snapshot(u.state()));
            event("first");
            VIEW.with_borrow_mut(|v| {
                v.as_mut()
                    .unwrap()
                    .dispatch(&[TransactionSpec {
                        effects: &[replacement.clone().reconfigure()],
                        ..Default::default()
                    }])
                    .unwrap()
            });
            Ok(())
        }),
        update_listener(|u| {
            assert!(!current().same_snapshot(u.state()));
            event("second");
            Err(ViewException::new("error after reentry"))
        }),
        exception_sink(|_| event("old sink")),
    ]);
    let start = EditorState::new_with_extensions(
        TextInput::Units(&[65]),
        EditorSelection::single(0, 0),
        initial,
    )
    .unwrap();
    let step = TransactionStep::apply(
        start
            .prepare_transaction(&[TransactionSpec {
                selection: Some(&EditorSelection::single(1, 1)),
                ..Default::default()
            }])
            .unwrap(),
    )
    .unwrap();
    VIEW.set(Some(EditorView::new(start)));
    let pending = VIEW.with_borrow_mut(|v| {
        v.as_mut()
            .unwrap()
            .update_deferred([step])
            .unwrap()
            .unwrap()
    });
    assert!(EVENTS.take().is_empty());
    assert_eq!(current().selection().main().head(), 1);
    let update = pending.notify(current);
    assert_eq!(update.transactions().len(), 1);
    assert_eq!(EVENTS.take(), ["first", "nested", "second", "new sink"]);
    VIEW.set(None);
}
