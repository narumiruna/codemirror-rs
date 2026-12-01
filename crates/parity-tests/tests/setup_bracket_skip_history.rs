use std::time::Duration;

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, Text, Transaction,
    setup::{SetupEditor, basic_setup},
    view::keymap::{KeyEvent, KeyModifiers, KeyPlatform},
};

fn editor() -> SetupEditor<()> {
    let state = EditorState::create_from_text(
        Text::new("aé "),
        Some(EditorSelection::single(4, 4)),
        Extension::default(),
    )
    .unwrap();
    basic_setup(state, KeyPlatform::Linux).unwrap()
}

fn snapshot(setup: &SetupEditor<()>, event: &str, suffix: &str) -> String {
    let view = setup.view();
    let selection = view.state().selection().main();
    format!(
        "event={event} text={} anchor={} head={} undo={}{suffix}",
        view.state().text().as_str(),
        selection.anchor(),
        selection.head(),
        view.undo_depth()
    )
}

#[test]
fn typed_closer_keeps_the_pinned_same_text_replacement_in_history() {
    let mut setup = editor();
    let mut states = vec![snapshot(&setup, "f6", "")];
    for (text, millis) in [("(", 1000), ("x", 2000), (")", 3000)] {
        assert!(
            setup
                .insert_text(text, Duration::from_millis(millis), ())
                .unwrap()
        );
        states.push(snapshot(&setup, "type", &format!(" inserted={text}")));
    }
    for millis in [4000, 5000, 6000] {
        setup
            .key_event(
                KeyEvent::new(
                    "z",
                    KeyModifiers {
                        control: true,
                        ..Default::default()
                    },
                ),
                Duration::from_millis(millis),
                (),
            )
            .unwrap();
        states.push(snapshot(&setup, "z", ""));
    }
    let expected: Vec<_> = include_str!("../host-probes/x11/browser.txt")
        .lines()
        .skip_while(|line| !line.starts_with("event=f6 "))
        .take_while(|line| !line.starts_with("event=f7 "))
        .collect();
    assert_eq!(states, expected);
}

#[test]
fn an_ordinary_same_text_edit_in_basic_setup_is_still_not_recorded() {
    let mut setup = editor();
    let change = ChangeSet::single(Change::new(1..3, "é")).unwrap();
    let before = setup.view().revision();
    setup
        .view_mut()
        .update(
            Transaction::new(change).with_user_event("input.type"),
            (),
            |_| (None, ()),
        )
        .unwrap();
    assert_eq!(setup.view().undo_depth(), 0);
    assert_eq!(setup.view().revision(), before);
    assert_eq!(setup.view().state().text().as_str(), "aé ");
}
