use std::time::Duration;

use codemirror_rs::view::keymap::{
    KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, KeySequence, Keymap,
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/keymap_legacy_codes.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn names_match_every_slot_in_the_pinned_legacy_code_tables() {
    let row = rows().find(|row| !row["names"].is_null()).unwrap();
    let names = row["names"].as_array().unwrap();
    assert_eq!(names.len(), 256);
    for (code, names) in (0..=255).zip(names) {
        for shifted in [false, true] {
            let modifiers = KeyModifiers {
                shift: shifted,
                ..KeyModifiers::default()
            };
            let event = KeyEvent::from_legacy_key_code(None, code, modifiers, KeyPlatform::Other);
            assert_eq!(json!(event.base_name), names[0], "base {code}");
            assert_eq!(json!(event.shifted_base_name), names[1], "shifted {code}");
            assert_eq!(event.name, names[usize::from(shifted) + 2], "event {code}");
        }
    }
    let event =
        KeyEvent::from_legacy_key_code(None, u16::MAX, KeyModifiers::default(), KeyPlatform::Other);
    assert_eq!((event.name, event.base_name), ("Unidentified", None));
}

#[test]
fn legacy_keys_dispatch_in_pinned_fallback_order_on_each_platform() {
    for row in rows().filter(|row| row["names"].is_null()) {
        let scenario = row["name"].as_str().unwrap();
        let platform_name = row["platform"].as_str().unwrap();
        let platform = match platform_name {
            "MacIntel" => KeyPlatform::Mac,
            "Win32" => KeyPlatform::Windows,
            "Linux x86_64" => KeyPlatform::Linux,
            "Other" => KeyPlatform::Other,
            _ => panic!("unknown platform {platform_name}"),
        };
        let bindings = row["bindings"].as_array().unwrap().iter().map(|binding| {
            let command = (
                binding[1].as_str().unwrap(),
                binding[2].as_bool().unwrap_or(true),
            );
            KeyBinding {
                key: Some(binding[0].as_str().unwrap().to_owned()),
                scope: binding[5].as_str().unwrap_or("editor").to_owned(),
                run: Some(command),
                prevent_default: binding[3] == true,
                stop_propagation: binding[4] == true,
                ..KeyBinding::default()
            }
        });
        let map = Keymap::new(platform, bindings).unwrap();
        let mut sequence = KeySequence::default();
        for (step, expected) in row["events"]
            .as_array()
            .unwrap()
            .iter()
            .zip(row["results"].as_array().unwrap())
        {
            let modifiers = step[2].as_str().unwrap();
            let key = KeyEvent::from_legacy_key_code(
                step[0].as_str(),
                step[1].as_u64().unwrap().try_into().unwrap(),
                KeyModifiers {
                    alt: modifiers.contains('a'),
                    control: modifiers.contains('c'),
                    meta: modifiers.contains('m'),
                    shift: modifiers.contains('s'),
                },
                platform,
            );
            let mut commands = Vec::new();
            let result = map.dispatch(
                step[4].as_str().unwrap_or("editor"),
                key,
                Duration::from_millis(expected["time"].as_u64().unwrap()),
                &mut sequence,
                |&(id, accepted)| {
                    commands.push(id);
                    accepted
                },
            );
            assert_eq!(
                json!({"key": key.name, "time": expected["time"], "handled": result.handled,
                "stopped": result.stop_propagation, "commands": commands}),
                *expected,
                "{platform_name}: {scenario}, {step}"
            );
        }
    }
}
