use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

use codemirror_rs::{
    autocomplete::utf16::{
        Completion, CompletionSourceResult, CompletionSourceSession, CompletionStatus,
        PickedCompletion, completion_source,
    },
    autocomplete::{
        Snippet,
        snippet::utf16::{SNIPPET_KEYMAP, SnippetCommand, active_snippet, insert_snippet},
    },
    language::javascript::{JavascriptOptions, utf16::javascript_extension},
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, Text, TextInput, TransactionSpec,
        command_keys::{
            CommandKeyContext, CommandKeyDispatcher, CommandKeyResult, SourceCompletionKeyContext,
        },
        setup::{basic_setup, minimal_setup},
        view::{
            EditorView,
            keymap::{KeyBinding, KeyEvent, KeyModifiers, KeyPlatform},
        },
    },
};

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn key(
    keys: &mut CommandKeyDispatcher,
    view: &mut EditorView,
    session: &mut CompletionSourceSession,
    key: &str,
    time: u64,
    opened: u64,
) -> CommandKeyResult {
    keys.dispatch_with_completion_sources(
        view,
        "editor",
        KeyEvent::new(
            key,
            KeyModifiers {
                control: key == " ",
                ..Default::default()
            },
        ),
        ms(time),
        CommandKeyContext::default(),
        SourceCompletionKeyContext {
            session,
            opened_at: ms(opened),
            visible_rows: None,
        },
    )
    .unwrap()
}

fn view(setup: Extension, calls: Arc<AtomicUsize>) -> EditorView {
    let options: Arc<[Arc<PickedCompletion>]> =
        [(b'a', &[0xd83d, 0xde00][..]), (b'b', &[0xdc00][..])]
            .into_iter()
            .map(|(label, units)| {
                Arc::new(PickedCompletion::from(&Completion {
                    insert: Some(units),
                    ..Completion::new(&[label as u16])
                }))
            })
            .collect();
    let ext = completion_source(Arc::new(move |state, pos, explicit| {
        assert!(explicit);
        assert!(pos <= state.text().len());
        calls.fetch_add(1, Relaxed);
        Ok(Some(CompletionSourceResult {
            from: pos,
            to: None,
            options: options.clone(),
            filter: false,
            commit_characters: Vec::new(),
            valid_for: None,
        }))
    }));
    let text = Text::from_lines(&[&[0xd800, 120]]).unwrap();
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(1, 1),
            Extension::group([setup, ext]),
        )
        .unwrap(),
    )
}

fn session(view: &EditorView) -> CompletionSourceSession {
    CompletionSourceSession::new(view.state(), Default::default(), |a, b| {
        a.label.cmp(b.label)
    })
    .unwrap()
}

#[test]
fn basic_keys_queue_cancel_move_and_pick_a_registered_source() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut view = view(basic_setup(), calls.clone());
    let mut session = session(&view);
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let started = key(&mut keys, &mut view, &mut session, " ", 0, 0);
    assert!(started.key.handled && started.host_action.is_none() && started.update.is_none());
    assert_eq!(session.status(), CompletionStatus::Pending);
    assert_eq!(session.deadline(), Some(ms(50)));
    assert!(
        key(&mut keys, &mut view, &mut session, "Escape", 10, 0)
            .key
            .handled
    );
    assert_eq!(session.status(), CompletionStatus::Inactive);
    assert!(!session.poll(ms(50)).unwrap());
    assert_eq!(calls.load(Relaxed), 0);

    assert!(
        key(&mut keys, &mut view, &mut session, " ", 60, 0)
            .key
            .handled
    );
    assert!(session.poll(ms(110)).unwrap());
    assert_eq!(session.status(), CompletionStatus::Active);
    assert_eq!(calls.load(Relaxed), 1);
    // Suppress the default action before the list allows movement.
    assert!(
        key(&mut keys, &mut view, &mut session, "ArrowDown", 184, 110)
            .key
            .handled
    );
    assert_eq!(session.ready().unwrap().selected_index(), Some(0));
    assert!(
        key(&mut keys, &mut view, &mut session, "ArrowDown", 185, 110)
            .key
            .handled
    );
    assert_eq!(session.ready().unwrap().selected_index(), Some(1));
    let picked = key(&mut keys, &mut view, &mut session, "Enter", 186, 110);
    assert!(picked.key.handled);
    let update = picked.update.unwrap();
    assert_eq!(view.state().text().to_units(), [0xd800, 0xdc00, 120]);
    assert!(!session.is_current(view.state()));
    for step in update.transactions() {
        session.update(step, ms(186)).unwrap();
    }
    assert!(session.is_current(view.state()));
    assert_eq!(session.status(), CompletionStatus::Inactive);
}

#[test]
fn basic_setup_accepts_a_stock_snippet_and_routes_its_dynamic_keys() {
    let text =
        Text::from_lines(&[&[47, 42, 0xd800, 42, 47], &[32, 32, 119, 104, 105, 108]]).unwrap();
    let at = text.len();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(at, at),
        Extension::group([
            basic_setup(),
            javascript_extension(JavascriptOptions::default()),
        ]),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let mut session = session(&view);
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    assert!(
        key(&mut keys, &mut view, &mut session, " ", 0, 0)
            .key
            .handled
    );
    assert!(session.poll(ms(50)).unwrap());
    let accepted = key(&mut keys, &mut view, &mut session, "Enter", 125, 50)
        .update
        .unwrap();
    let lines: Vec<_> = ["  while () {", "    ", "  }"]
        .map(|str| str.encode_utf16().collect::<Vec<_>>())
        .into();
    assert_eq!(
        view.state().text().to_lines(),
        [
            &[47, 42, 0xd800, 42, 47][..],
            &lines[0],
            &lines[1],
            &lines[2]
        ]
    );
    assert_eq!(
        active_snippet(view.state())
            .unwrap()
            .unwrap()
            .active_field(),
        0
    );
    assert!(
        accepted.transactions()[0]
            .transaction()
            .is_user_event("input.complete")
    );
    for step in accepted.transactions() {
        session.update(step, ms(125)).unwrap();
    }
    assert_eq!(session.status(), CompletionStatus::Inactive);
    let tab = keys
        .dispatch_with_context(
            &mut view,
            "editor",
            KeyEvent::new("Tab", Default::default()),
            ms(126),
            CommandKeyContext::default(),
        )
        .unwrap();
    assert!(tab.key.handled);
    assert!(tab.update.is_some());
    assert!(active_snippet(view.state()).unwrap().is_none());
    assert_eq!(view.state().selection().main().head(), 23);
}

#[test]
fn snippet_keymap_tracks_a_reconfigured_compartment() {
    let slot = Compartment::new();
    let keys =
        |name| SNIPPET_KEYMAP.of(Arc::new(vec![KeyBinding::new(name, SnippetCommand::Next)]));
    let start = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        slot.of(keys("F2")),
    )
    .unwrap();
    let plan = insert_snippet(
        &start,
        &Snippet::parse("${1:a} ${2:b} ${0}"),
        0..0,
        &[32, 32],
    )
    .unwrap();
    let installed = plan.apply(&start).unwrap().state;
    let mut view = EditorView::new(installed);
    let mut dispatcher = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let press = |dispatcher: &mut CommandKeyDispatcher, view: &mut EditorView, name| {
        dispatcher
            .dispatch_with_context(
                view,
                "editor",
                KeyEvent::new(name, Default::default()),
                ms(0),
                CommandKeyContext::default(),
            )
            .unwrap()
            .key
            .handled
    };
    assert!(!press(&mut dispatcher, &mut view, "Tab"));
    assert!(press(&mut dispatcher, &mut view, "F2"));
    let edit = view
        .state()
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(keys("F3"))],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    let mut view = EditorView::new(edit);
    assert!(!press(&mut dispatcher, &mut view, "F2"));
    assert!(press(&mut dispatcher, &mut view, "F3"));
    assert!(active_snippet(view.state()).unwrap().is_none());
}

#[test]
fn minimal_setup_does_not_route_source_completion_keys() {
    let mut view = view(minimal_setup(), Arc::new(AtomicUsize::new(0)));
    let mut session = session(&view);
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    assert!(
        !key(&mut keys, &mut view, &mut session, " ", 0, 0)
            .key
            .handled
    );
    assert_eq!(session.status(), CompletionStatus::Inactive);
}
