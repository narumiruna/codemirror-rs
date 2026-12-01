//! Scoped key dispatch from the SHA-512-pinned @codemirror/view 6.44.0 browser replay.

use std::time::Duration;

use codemirror_rs::view::keymap::{
    KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, KeySequence, Keymap,
};
use serde_json::{Value, json};

fn check(legacy: bool) {
    let map = Keymap::new(
        KeyPlatform::Linux,
        [KeyBinding {
            scope: "panel".into(),
            stop_propagation: true,
            ..KeyBinding::new("Ctrl-k Enter", "complete")
        }],
    )
    .unwrap();
    let mut differences = Vec::new();
    for row in include_str!("fixtures/view_keymap_modifier_prefix.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let mut sequence = KeySequence::default();
        let mut observations = Vec::new();
        for (index, key) in row["keys"].as_array().unwrap().iter().enumerate() {
            let name = key["key"].as_str().unwrap();
            let modifiers = KeyModifiers {
                alt: key["altKey"] == true,
                control: key["ctrlKey"] == true,
                shift: key["shiftKey"] == true,
                ..KeyModifiers::default()
            };
            let event = if legacy {
                KeyEvent::from_legacy_key_code(
                    Some(name),
                    u16::try_from(key["keyCode"].as_u64().unwrap()).unwrap(),
                    modifiers,
                    KeyPlatform::Linux,
                )
            } else {
                KeyEvent::new(name, modifiers)
            };
            let mut calls = Vec::new();
            let result = map.dispatch(
                "panel",
                event,
                Duration::from_millis(index as u64),
                &mut sequence,
                |command| {
                    calls.push(*command);
                    true
                },
            );
            observations.push(json!({
                "handled": result.handled,
                "stopped": result.stop_propagation,
                "calls": calls,
            }));
        }
        if json!(observations) != row["results"] {
            differences.push(format!(
                "{}: expected {}, observed {}",
                row["name"],
                row["results"],
                json!(observations)
            ));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn canonical_modifier_names_preserve_a_pending_prefix() {
    check(false);
}

#[test]
fn legacy_modifier_codes_match_the_same_prefix_replay() {
    check(true);
}
