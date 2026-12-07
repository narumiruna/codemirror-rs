//! Use Windows ICU on the exact text passed by a dispatched group/subword command.
#![cfg(windows)]
#[path = "../../commands/tests/fixtures/native_motion_host.rs"]
mod host;
use codemirror_rs::{
    Assoc,
    commands::bindings::CommandId,
    utf16::{
        EditorSelection, EditorState, Extension, StateConfig, TextInput,
        command_keys::{CommandGeometry, CommandKeyDispatcher},
        commands::{bidi_group_geometry, bidi_subword_geometry},
        view::{
            EditorView,
            keymap::{KeyBinding, KeyEvent, KeyPlatform, keymap_input},
        },
    },
    view::bidi::Direction,
};
use serde_json::{Value, json};
use std::time::Duration;
#[test]
fn installed_words_match_native_segmentation_and_bidi_motion() {
    let mut host = host::Host::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../commands/tests/fixtures/native_motion.ps1"
    ));
    for line in
        include_str!("../../commands/tests/fixtures/projected_motion/native_words.jsonl").lines()
    {
        let case: Value = serde_json::from_str(line).unwrap();
        let id = *CommandId::ALL
            .iter()
            .find(|id| id.upstream_name() == case["id"])
            .unwrap();
        let spans: Vec<[usize; 2]> = serde_json::from_value(case["spans"].clone()).unwrap();
        let main = spans.len() - 1;
        let units: Vec<_> = case["doc"].as_str().unwrap().encode_utf16().collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::new(
                spans
                    .into_iter()
                    .map(|[a, h]| EditorSelection::range(a, h, None, None, None))
                    .collect(),
                main,
            )
            .unwrap(),
            Extension::group([
                StateConfig::new(&[], true).into(),
                keymap_input(vec![KeyBinding::new("F2", id)]),
            ]),
        )
        .unwrap();
        let dir = if case["direction"] == "rtl" {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let mut calls = case["calls"].as_array().unwrap().iter();
        let mut group = bidi_group_geometry(&state, |_| dir);
        let mut subword = bidi_subword_geometry(
            &state,
            |_| dir,
            |text, side| {
                let call = calls.next().expect("unexpected segmenter call");
                assert_eq!(String::from_utf16(text).unwrap(), call[0]);
                let boundary = host.word(text, side);
                let offsets: Vec<usize> = serde_json::from_value(call[1].clone()).unwrap();
                let expected = if side == Assoc::After {
                    offsets.get(1)
                } else {
                    offsets.last().filter(|&&n| n != 0)
                };
                assert_eq!(boundary, expected.copied(), "{line}");
                boundary
            },
        );
        let mut view = EditorView::new(state.clone());
        let result = CommandKeyDispatcher::new(KeyPlatform::Windows)
            .dispatch(
                &mut view,
                "editor",
                KeyEvent::new("F2", Default::default()),
                Duration::from_secs(1),
                CommandGeometry {
                    main_direction: Some(dir),
                    horizontal: Some(&mut group),
                    subword: Some(&mut subword),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            json!(result.command.map(CommandId::upstream_name)),
            case["id"]
        );
        assert_eq!(result.key.handled, case["handled"]);
        drop(subword);
        assert!(calls.next().is_none());
        let s = view.state().selection();
        assert_eq!(case["main"], s.main_index());
        let ranges: Vec<_> = s
            .ranges()
            .iter()
            .map(|r| {
                json!([
                    r.anchor(),
                    r.head(),
                    match r.assoc() {
                        None => 0,
                        Some(Assoc::Before) => -1,
                        Some(Assoc::After) => 1,
                    },
                    r.bidi_level()
                ])
            })
            .collect();
        assert_eq!(case["ranges"], json!(ranges), "{line}");
    }
}
