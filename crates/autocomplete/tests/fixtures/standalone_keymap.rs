//! Consumer of the extracted codemirror-rs bundle, not workspace-private types.
use codemirror_rs::{
    Precedence,
    autocomplete::utf16::*,
    utf16::{
        EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
        command_keys::CommandKeyDispatcher,
        view::{
            EditorView,
            keymap::{KeyBinding, KeyEvent, KeyPlatform, NativeCommand, keymap_input},
        },
    },
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

#[test]
fn native_declines_fall_through_stock_in_extension_order() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let binding = |name, accept| {
        let calls = calls.clone();
        keymap_input(vec![KeyBinding::new(
            "Escape",
            NativeCommand::new(move |_| {
                calls.lock().unwrap().push(name);
                accept
            }),
        )])
    };
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        Extension::group([
            binding("before", false).with_precedence(Precedence::Highest),
            autocompletion(),
            completion_source(Arc::new(|_, _, _| Ok(None))),
            binding("after", true),
        ]),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    view.dispatch(&[TransactionSpec {
        effects: &[completion_active_effect(true)],
        ..Default::default()
    }])
    .unwrap();
    assert_eq!(completion_status(view.state()), CompletionStatus::Pending);
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    for expected in include_str!("fixtures/key_order.txt").lines().take(2) {
        let result = keys
            .dispatch(
                &mut view,
                "editor",
                KeyEvent::new("Escape", Default::default()),
                Duration::ZERO,
                Default::default(),
            )
            .unwrap();
        assert!(result.key.handled);
        assert_eq!(completion_status(view.state()), CompletionStatus::Inactive);
        assert_eq!(
            std::mem::take(&mut *calls.lock().unwrap()).join(","),
            expected
        );
    }
}

#[test]
fn stock_accept_reads_the_state_after_a_declining_native_command() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let clock = Arc::new(AtomicU64::new(0));
    let timer = clock.clone();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        Extension::group([
            keymap_input(vec![KeyBinding::new(
                "Enter",
                NativeCommand::new(|v| {
                    v.dispatch(&[TransactionSpec {
                        effects: &[set_selected_completion(Some(1))],
                        ..Default::default()
                    }])
                    .unwrap();
                    false
                }),
            )])
            .with_precedence(Precedence::Highest),
            autocompletion_with(
                Default::default(),
                move || Duration::from_millis(timer.load(Ordering::Relaxed)),
                compare_completions,
            ),
            completion_source(Arc::new(|_, _, _| {
                Ok(Some(CompletionSourceResult {
                    from: 0,
                    to: None,
                    filter: false,
                    options: ["a", "b"]
                        .map(|s| {
                            Arc::new(PickedCompletion::from(&Completion::new(
                                &s.encode_utf16().collect::<Vec<_>>(),
                            )))
                        })
                        .into(),
                    commit_characters: vec![],
                    valid_for: None,
                }))
            })),
        ]),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    view.dispatch(&[TransactionSpec {
        effects: &[completion_active_effect(true)],
        ..Default::default()
    }])
    .unwrap();
    clock.store(100, Ordering::Relaxed);
    ViewCompletions::poll(&mut view).unwrap();
    clock.store(200, Ordering::Relaxed);
    let result = CommandKeyDispatcher::new(KeyPlatform::Linux)
        .dispatch(
            &mut view,
            "editor",
            KeyEvent::new("Enter", Default::default()),
            Duration::from_millis(200),
            Default::default(),
        )
        .unwrap();
    assert!(result.key.handled);
    assert_eq!(
        String::from_utf16(&view.state().text().to_units()).unwrap(),
        include_str!("fixtures/key_order.txt")
            .lines()
            .nth(2)
            .unwrap()
    );
}
