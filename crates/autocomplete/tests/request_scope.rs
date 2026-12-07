use codemirror_autocomplete::autocomplete::utf16::*;
use codemirror_state::utf16::{
    EditorSelection, EditorState, Extension, Text, TextInput, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

#[test]
fn override_uses_selection_start_and_per_request_abort_policy() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let request = Arc::new(Mutex::new(None));
    let clock = Arc::new(AtomicU64::new(0));
    let timer = clock.clone();
    let calls = events.clone();
    let receipt = request.clone();
    let source = DeferredCompletionSource::new(false, move |r| {
        calls
            .lock()
            .unwrap()
            .push(format!("start {} {}", r.position(), r.explicit()));
        for (name, flag) in [("first", false), ("second", true)] {
            let calls = calls.clone();
            r.on_abort(flag, move |r| {
                calls
                    .lock()
                    .unwrap()
                    .push(format!("{name} {}", r.aborted()))
            });
        }
        *receipt.lock().unwrap() = Some(r);
    });
    let ext = Extension::group([
        autocompletion_with(
            CompletionSourceConfig {
                activate_on_typing: false,
                ..Default::default()
            },
            move || Duration::from_millis(timer.load(Relaxed)),
            compare_completions,
        ),
        completion_source(Arc::new(|_, _, _| {
            panic!("override did not mask language data")
        })),
        override_completion_sources(Arc::from([CompletionProvider::Deferred(source)])),
    ]);
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&"🦀xyz".encode_utf16().collect::<Vec<_>>()),
            EditorSelection::single(2, 5),
            ext,
        )
        .unwrap(),
    );
    view.dispatch(&[TransactionSpec {
        effects: &[completion_active_effect(true)],
        ..Default::default()
    }])
    .unwrap();
    clock.store(90, Relaxed);
    ViewCompletions::poll(&mut view).unwrap();
    let r = request.lock().unwrap().take().unwrap();
    view.apply_input(2..5, &Text::from_units(&[97]).unwrap(), None)
        .unwrap();
    events
        .lock()
        .unwrap()
        .push(format!("aborted {}", r.aborted()));
    r.on_abort(false, |_| panic!("late registration must not run"));
    let session = &mut ViewCompletions::get_mut(&mut view).unwrap().session;
    assert!(
        !session
            .resolve(
                &r,
                Ok(Some(CompletionSourceResult {
                    from: 2,
                    to: None,
                    options: Arc::from([Arc::new(PickedCompletion::from(&Completion::new(&[97])))]),
                    valid_for: None,
                    filter: true,
                    commit_characters: vec![]
                }))
            )
            .unwrap()
    );
    events
        .lock()
        .unwrap()
        .push(format!("rows {}", session.displayed_rows().len()));
    assert_eq!(
        events.lock().unwrap().join("\n"),
        include_str!("fixtures/request_scope.txt").trim_end()
    );
}
