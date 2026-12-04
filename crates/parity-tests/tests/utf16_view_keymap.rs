use std::time::Duration;

use codemirror_rs::utf16::{
    ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Precedence, SelectionRange,
    StateEffect, TextInput, TransactionSpec,
    view::keymap::{
        KeyBinding, KeyDispatchError, KeyDispatcher, KeyEvent, KeyModifiers, KeyPlatform,
        KeyResult, KeymapError, keymap_input, keymap_inputs,
    },
};
use serde_json::{Value, json};

fn state(extensions: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&[0xd800, 0x61, 0xd83d, 0xde00]),
        EditorSelection::new(vec![SelectionRange::new(3, 3)], 0).unwrap(),
        extensions,
    )
    .unwrap()
}

fn apply_effect(state: &EditorState, effect: StateEffect) -> EditorState {
    state
        .prepare_transaction(&[TransactionSpec {
            effects: &[effect],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

fn slot_keys(phase: &'static str) -> Extension {
    let mut keys = vec![
        KeyBinding::new("Home", "decline"),
        KeyBinding::new("Home", phase),
    ];
    if phase == "gone" {
        return keymap_input(keys).with_precedence(Precedence::Low);
    }
    keys.extend([
        KeyBinding {
            scope: "editor popup".into(),
            stop_propagation: true,
            ..KeyBinding::new("Ctrl-k f", phase)
        },
        KeyBinding::new("Ctrl-k x f", "deep"),
    ]);
    keymap_input(keys).with_precedence(Precedence::High)
}

fn stop(key: &str, id: &'static str, prevent_default: bool) -> KeyBinding<&'static str> {
    KeyBinding {
        prevent_default,
        stop_propagation: true,
        ..KeyBinding::new(key, id)
    }
}

#[test]
fn scoped_dispatch_matches_pinned_view_through_compartment_updates() {
    let slot = Compartment::new();
    let mut state = state(Extension::group([
        keymap_input(vec![
            KeyBinding::new("Home", "fixed"),
            KeyBinding::new("f", "editor"),
            KeyBinding {
                scope: "panel".into(),
                ..KeyBinding::new("f", "panel")
            },
            stop("Escape", "alias", false),
            stop("Ctrl-Shift-1", "decline", true),
            KeyBinding::new("Ctrl-!", "shifted"),
            stop("Ctrl-Shift-2", "decline", true),
        ]),
        slot.of(slot_keys("old")),
    ]));
    let mut dispatcher = KeyDispatcher::<&str>::new(KeyPlatform::Linux);
    for line in include_str!("fixtures/utf16_view_keymap.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if let Some(phase) = row["change"].as_str() {
            let keys = match phase {
                "new" => slot_keys("new"),
                "gone" => slot_keys("gone"),
                _ => panic!("unexpected phase: {phase}"),
            };
            state = apply_effect(&state, slot.reconfigure(keys));
        }
        let modifiers = row["modifiers"].as_str().unwrap();
        let event = KeyEvent::from_legacy_key_code(
            row["key"].as_str(),
            row["keyCode"].as_u64().unwrap().try_into().unwrap(),
            KeyModifiers {
                alt: modifiers.contains('a'),
                control: modifiers.contains('c'),
                shift: modifiers.contains('s'),
                ..Default::default()
            },
            KeyPlatform::Linux,
        );
        let mut commands = Vec::new();
        let result = dispatcher
            .dispatch(
                &state,
                row["scope"].as_str().unwrap(),
                event,
                Duration::from_millis(row["time"].as_u64().unwrap()),
                |&id| {
                    commands.push(id);
                    id != "decline"
                },
            )
            .unwrap();
        assert_eq!(
            json!([result.handled, result.stop_propagation, commands]),
            json!([row["handled"], row["stopped"], row["commands"]]),
            "{line}",
        );
    }
}

#[test]
fn platform_overrides_shift_and_typed_group_order() {
    let state = state(Extension::group([
        keymap_input(vec![KeyBinding {
            mac: Some("Mod-ArrowLeft".into()),
            windows: Some("Ctrl-Home".into()),
            linux: Some("Ctrl-ArrowLeft".into()),
            shift: Some("select"),
            scope: "editor panel".into(),
            ..KeyBinding::new("Home", "move")
        }]),
        keymap_input(vec![KeyBinding::new("Invalid-Home", 7u8)])
            .with_precedence(Precedence::Highest),
    ]));
    let inputs = keymap_inputs(&state).unwrap();
    assert_eq!(inputs.len(), 2);
    assert_eq!(
        inputs[0].downcast_ref::<Vec<KeyBinding<u8>>>().unwrap()[0].run,
        Some(7)
    );
    assert_eq!(
        inputs[1].downcast_ref::<Vec<KeyBinding<&str>>>().unwrap()[0].run,
        Some("move")
    );
    for (platform, name, control, meta) in [
        (KeyPlatform::Mac, "ArrowLeft", false, true),
        (KeyPlatform::Windows, "Home", true, false),
        (KeyPlatform::Linux, "ArrowLeft", true, false),
        (KeyPlatform::Other, "Home", false, false),
    ] {
        let mut dispatcher = KeyDispatcher::<&str>::new(platform);
        for (scope, shift, expected) in [
            ("panel", true, Some("select")),
            ("editor", false, Some("move")),
            ("unknown", false, None),
        ] {
            let event = KeyEvent::new(
                name,
                KeyModifiers {
                    control,
                    meta,
                    shift,
                    ..Default::default()
                },
            );
            let mut command = None;
            let result = dispatcher
                .dispatch(&state, scope, event, Duration::ZERO, |&id| {
                    command = Some(id);
                    true
                })
                .unwrap();
            assert_eq!(command, expected);
            assert_eq!(result.handled, expected.is_some());
        }
    }
}

#[test]
fn caller_edits_losslessly_and_dispatch_uses_one_catalog_per_event() {
    let mut state = state(keymap_input(vec![
        KeyBinding {
            any: Some("reconfigure"),
            ..KeyBinding::default()
        },
        KeyBinding::new("Enter", "insert"),
    ]));
    let original = state.clone();
    let event = KeyEvent::new("Enter", KeyModifiers::default());
    let mut dispatcher = KeyDispatcher::<&str>::new(KeyPlatform::Other);
    let result = dispatcher
        .dispatch(&original, "editor", event, Duration::ZERO, |&id| match id {
            "reconfigure" => {
                let effect = keymap_input(vec![KeyBinding::new("Enter", "new")]).reconfigure();
                state = apply_effect(&state, effect);
                false
            }
            "insert" => {
                let at = state.selection().main().head();
                state = state
                    .update_specs(
                        &[ChangeSpec {
                            range: at..at,
                            insert: TextInput::Units(&[0xd800]),
                        }],
                        None,
                    )
                    .unwrap()
                    .state;
                true
            }
            _ => panic!("unexpected command: {id}"),
        })
        .unwrap();
    assert!(result.handled);
    assert_eq!(
        state.slice_doc(0..5).unwrap(),
        [0xd800, 0x61, 0xd83d, 0xd800, 0xde00]
    );
    assert_eq!(
        original.slice_doc(0..4).unwrap(),
        [0xd800, 0x61, 0xd83d, 0xde00]
    );

    let mut command = None;
    let result = dispatcher
        .dispatch(&state, "editor", event, Duration::ZERO, |&id| {
            command = Some(id);
            true
        })
        .unwrap();
    assert!(result.handled);
    assert_eq!(command, Some("new"));
}

#[test]
fn invalid_bindings_return_an_error_and_the_host_can_clear_a_sequence() {
    let invalid = state(keymap_input(vec![KeyBinding::new("Invalid-Enter", "open")]));
    let valid = state(keymap_input(vec![KeyBinding::new("k Enter", "open")]));
    let mut dispatcher = KeyDispatcher::<&str>::new(KeyPlatform::Other);
    let enter = KeyEvent::new("Enter", KeyModifiers::default());
    assert_eq!(
        dispatcher.dispatch(
            &invalid,
            "editor",
            enter,
            Duration::ZERO,
            |_| unreachable!()
        ),
        Err(KeyDispatchError::Binding(KeymapError::UnknownModifier(
            "Invalid".into()
        )))
    );
    let prefix = KeyEvent::new("k", KeyModifiers::default());
    assert!(
        dispatcher
            .dispatch(&valid, "editor", prefix, Duration::ZERO, |_| unreachable!())
            .unwrap()
            .handled
    );
    dispatcher.clear_sequence();
    assert_eq!(
        dispatcher.dispatch(&valid, "editor", enter, Duration::ZERO, |_| unreachable!()),
        Ok(KeyResult::default())
    );
}
