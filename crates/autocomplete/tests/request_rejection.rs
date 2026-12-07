use codemirror_autocomplete::autocomplete::utf16::*;
use codemirror_state::utf16::{
    EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
};
use codemirror_view::view::utf16::{EditorView, ViewException, exception_sink};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

#[test]
fn rejected_request_closes_newer_publication_on_its_own_view() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let calls_copy = calls.clone();
    let clock = Arc::new(AtomicU64::new(0));
    let clock_copy = clock.clone();
    let events = Arc::new(Mutex::new(Vec::new()));
    let errors = events.clone();
    let ext = Extension::group([
        autocompletion_with(
            Default::default(),
            move || Duration::from_millis(clock_copy.load(Relaxed)),
            compare_completions,
        ),
        deferred_completion_source(DeferredCompletionSource::new(false, move |r| {
            calls_copy.lock().unwrap().push(r)
        })),
        exception_sink(move |e| errors.lock().unwrap().push(format!("error {}", e.message))),
    ]);
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[97, 98]),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap();
    let mut foreign = EditorView::new(state.clone());
    let mut view = EditorView::new(state);
    let start = |v: &mut EditorView, at| {
        v.dispatch(&[TransactionSpec {
            effects: &[completion_active_effect(true)],
            ..Default::default()
        }])
        .unwrap();
        clock.store(at, Relaxed);
        assert!(ViewCompletions::poll(v).unwrap());
        calls.lock().unwrap().pop().unwrap()
    };
    let old = start(&mut view, 70);
    view.dispatch(&[TransactionSpec {
        selection: Some(&EditorSelection::single(2, 2)),
        ..Default::default()
    }])
    .unwrap();
    events
        .lock()
        .unwrap()
        .push(format!("aborted {}", old.aborted()));
    let fresh = start(&mut view, 150);
    let label: Vec<_> = "fresh".encode_utf16().collect();
    let result = CompletionSourceResult {
        from: fresh.position(),
        to: None,
        options: Arc::from([Arc::new(PickedCompletion::from(&Completion::new(&label)))]),
        filter: true,
        commit_characters: vec![],
        valid_for: None,
    };
    assert!(ViewCompletions::settle(&mut view, &fresh, Ok(Some(Arc::new(result.into())))).unwrap());
    events.lock().unwrap().push(format!(
        "before {}",
        String::from_utf16_lossy(
            &ViewCompletions::get(&view)
                .unwrap()
                .session
                .displayed_rows()[0]
                .item
                .label
        )
    ));
    let error = || Err(ViewException::new("old"));
    assert!(!ViewCompletions::settle(&mut foreign, &old, error()).unwrap());
    assert!(ViewCompletions::settle(&mut view, &old, error()).unwrap());
    assert!(!ViewCompletions::settle(&mut view, &old, error()).unwrap());
    events.lock().unwrap().push(format!(
        "after {}",
        ViewCompletions::get(&view)
            .unwrap()
            .session
            .displayed_rows()
            .len()
    ));
    assert_eq!(
        events.lock().unwrap().join("\n"),
        include_str!("fixtures/request_rejection.txt").trim_end()
    );
}
