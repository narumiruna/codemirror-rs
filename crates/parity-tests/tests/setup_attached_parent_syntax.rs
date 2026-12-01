use std::{
    future::Future,
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
    time::Duration,
};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, Text,
    language::select_native_parent_syntax,
    language_data::{CatalogLanguageExt, LANGUAGES, LanguageDescription, NativeLanguageSupport},
    setup::{SetupKeyContext, basic_setup},
    view::keymap::{KeyEvent, KeyModifiers, KeyPlatform},
};
use serde_json::{Value, json};

fn load(name: &str) -> NativeLanguageSupport {
    static LOAD: Mutex<()> = Mutex::new(());
    let _guard = LOAD.lock().unwrap();
    let description = LanguageDescription::match_name(LANGUAGES, name, false).unwrap();
    let handle = description.catalog_support_load().unwrap();
    let Poll::Ready(Ok(support)) =
        pin!(handle.load()).poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("expected cached stock support for {name}");
    };
    *support
}

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn key() -> KeyEvent<'static> {
    KeyEvent::new(
        "i",
        KeyModifiers {
            control: true,
            ..Default::default()
        },
    )
}

fn snapshot(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|range| json!([range.anchor(), range.head(), range.undirectional()]))
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/setup_attached_parent_syntax.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

#[test]
fn mod_i_reads_standalone_catalog_attachments_and_explicit_syntax() {
    for row in rows() {
        for attached in [true, false] {
            check_steps(&row, attached);
        }
    }
}

fn check_steps(row: &Value, attached: bool) {
    let name = format!("{} (attached={attached})", row["name"]);
    let source = row["source"].as_str().unwrap();
    let support = load(row["language"].as_str().unwrap());
    let ranges = row["start"]["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| EditorSelection::single(byte(&row[0]), byte(&row[1])).main())
        .collect();
    let selection = EditorSelection::new(ranges, byte(&row["start"]["main"])).unwrap();
    let explicit = (!attached).then(|| support.parse(Text::new(source)).unwrap());
    let extension = Extension::group([
        if attached {
            support.extension().unwrap()
        } else {
            Extension::default()
        },
        ALLOW_MULTIPLE_SELECTIONS.of(true),
    ]);
    let state =
        EditorState::create_from_text(Text::new(source), Some(selection), extension).unwrap();
    let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
    assert_eq!(
        snapshot(setup.view().state().selection()),
        row["start"],
        "{name}"
    );
    for (step, expected) in row["steps"].as_array().unwrap().iter().enumerate() {
        let before = setup.view().state().selection().clone();
        let result = setup
            .key_event_with(
                key(),
                Duration::from_millis(step as u64),
                (),
                SetupKeyContext {
                    syntax: explicit.as_ref().map(|doc| doc.syntax()),
                    ..Default::default()
                },
            )
            .unwrap();
        let view = setup.view();
        let mut actual = snapshot(view.state().selection());
        let done = &before != view.state().selection();
        actual["done"] = done.into();
        assert!(!done || result.key.handled, "{name}: not handled");
        assert_eq!(&actual, expected, "{name} step {step}");
        assert_eq!(view.state().text().as_str(), source);
        assert_eq!(view.undo_depth(), 0);
    }
}

#[test]
fn stale_explicit_syntax_is_not_used_for_selection() {
    let support = load("JavaScript");
    let source = "const x = call(12);";
    let at = source.find("12").unwrap() + 1;
    let state = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(at, at)),
        support.extension().unwrap(),
    )
    .unwrap();
    let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
    let stale = support.parse(Text::new("const x = call(13);")).unwrap();
    assert!(
        select_native_parent_syntax(setup.view().state(), Some(stale.syntax()))
            .unwrap()
            .is_none()
    );
    setup
        .key_event_with(
            key(),
            Duration::ZERO,
            (),
            SetupKeyContext {
                syntax: Some(stale.syntax()),
                ..Default::default()
            },
        )
        .unwrap();
    // Basic Setup filters stale host syntax before considering the attachment.
    assert_eq!(
        setup.view().state().selection().main().range(),
        at - 1..at + 1
    );
}

#[test]
fn a_crlf_interior_does_not_expand_or_prevent_expansion_at_another_caret() {
    let support = load("JavaScript");
    let source = "const x = 1;\r\nconst y = call(12);";
    let split = source.find('\r').unwrap() + 1;
    let at = source.find("(12").unwrap() + 2;
    let selection = EditorSelection::new(
        vec![
            EditorSelection::single(split, split).main(),
            EditorSelection::single(at, at).main(),
        ],
        1,
    )
    .unwrap();
    let state = EditorState::create_from_text(
        Text::new(source),
        Some(selection),
        Extension::group([
            support.extension().unwrap(),
            ALLOW_MULTIPLE_SELECTIONS.of(true),
        ]),
    )
    .unwrap();
    let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
    setup
        .key_event_with(key(), Duration::ZERO, (), SetupKeyContext::default())
        .unwrap();
    let selection = setup.view().state().selection();
    assert_eq!(selection.ranges()[0].range(), split..split);
    assert_eq!(selection.main().range(), at - 1..at + 1);
}
