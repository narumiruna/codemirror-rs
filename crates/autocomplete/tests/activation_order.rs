use codemirror_autocomplete::autocomplete::utf16::*;
use codemirror_state::utf16::{
    EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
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
fn predicate_runs_per_source_before_the_view_worker() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let count = AtomicU64::new(0);
    let trace = events.clone();
    let clock = Arc::new(AtomicU64::new(0));
    let timer = clock.clone();
    let providers = ["a", "b"].map(|name| {
        let events = events.clone();
        CompletionProvider::Sync(Arc::new(move |_, pos, explicit| {
            events
                .lock()
                .unwrap()
                .push(format!("source {name} {explicit}"));
            Ok(Some(CompletionSourceResult {
                from: pos,
                to: None,
                options: Arc::from([Arc::new(PickedCompletion::from(&Completion::new(
                    &name.encode_utf16().collect::<Vec<_>>(),
                )))]),
                valid_for: None,
                filter: false,
                commit_characters: vec![],
            }))
        }))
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
        override_completion_sources(providers.into()),
        activate_on_completion(move |c| {
            let n = count.fetch_add(1, Relaxed) + 1;
            trace.lock().unwrap().push(format!(
                "predicate {n} {}",
                String::from_utf16_lossy(&c.label)
            ));
            n == 2
        }),
    ]);
    let mut v = EditorView::new(
        EditorState::new_with_extensions(TextInput::Units(&[]), EditorSelection::single(0, 0), ext)
            .unwrap(),
    );
    v.dispatch(&[TransactionSpec {
        effects: &[completion_active_effect(true)],
        ..Default::default()
    }])
    .unwrap();
    clock.store(90, Relaxed);
    ViewCompletions::poll(&mut v).unwrap();
    let state = v.state().clone();
    let pick = ViewCompletions::get(&v)
        .unwrap()
        .session
        .ready()
        .unwrap()
        .accept_selected(&state)
        .unwrap()
        .unwrap();
    v.dispatch_prepared(pick).unwrap();
    clock.store(220, Relaxed);
    ViewCompletions::poll(&mut v).unwrap();
    events.lock().unwrap().push(format!(
        "rows {}",
        ViewCompletions::get(&v)
            .unwrap()
            .session
            .displayed_rows()
            .iter()
            .map(|r| String::from_utf16_lossy(&r.item.label))
            .collect::<Vec<_>>()
            .join(",")
    ));
    assert_eq!(
        events.lock().unwrap().join("\n"),
        include_str!("fixtures/activation_order.txt").trim_end()
    );
}
