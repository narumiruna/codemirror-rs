use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    EditorState, Extension,
    view::{
        EditorView, TabFocusMode,
        events::{HostEvent, host_event_handler, host_event_observer},
        keymap::{KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, KeySequence, Keymap},
    },
};
use serde_json::{Value, json};

#[test]
fn tab_focus_routes_keys_like_pinned_chromium() {
    let capture = include_str!("fixtures/view_tab_focus.jsonl");
    assert_eq!(capture.lines().count(), 8);
    for row in capture.lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let trace = Arc::new(Mutex::new(Vec::new()));
        let extensions = Extension::group([
            host_event_observer("keydown", {
                let trace = trace.clone();
                move |_, _| {
                    trace.lock().unwrap().push("observe");
                    Ok(())
                }
            }),
            host_event_handler("keydown", {
                let trace = trace.clone();
                move |_, event| {
                    trace.lock().unwrap().push("handle");
                    match event.data::<Option<String>>().unwrap().as_deref() {
                        Some("handle") => Ok(true),
                        Some("prevent") => {
                            event.prevent_default();
                            Ok(false)
                        }
                        _ => Ok(false),
                    }
                }
            }),
        ]);
        let mut view = EditorView::<()>::new(
            EditorState::with_extensions("a😀b", extensions.clone()).unwrap(),
        );
        let map = Keymap::new(
            KeyPlatform::Other,
            ["Tab", "Shift-Tab", "k a"].map(|key| KeyBinding::new(key, key)),
        )
        .unwrap();
        let mut sequence = KeySequence::default();
        let mut expected = row["results"].as_array().unwrap().iter();
        for step in row["steps"].as_array().unwrap() {
            let time = Duration::from_millis(step["time"].as_u64().unwrap());
            if let Some(mode) = step.get("mode") {
                let mode = match mode {
                    Value::Null => None,
                    Value::Bool(true) => Some(TabFocusMode::Enabled),
                    Value::Bool(false) => Some(TabFocusMode::Disabled),
                    _ => Some(TabFocusMode::Until(
                        time + Duration::from_millis(mode.as_u64().unwrap()),
                    )),
                };
                view.set_tab_focus_mode(mode);
            } else if step["replace"] == true {
                view.set_state(EditorState::with_extensions("new😀", extensions.clone()).unwrap());
                sequence.clear();
            } else {
                let code = u16::try_from(step["event"][0].as_u64().unwrap()).unwrap();
                let key = KeyEvent::from_legacy_key_code(
                    step["event"][1].as_str(),
                    code,
                    KeyModifiers {
                        shift: step["event"][2] == true,
                        ..KeyModifiers::default()
                    },
                    KeyPlatform::Other,
                );
                let cancel = step["cancel"].as_str().map(str::to_owned);
                let mut event = HostEvent::keydown(&cancel, key, time, true, false);
                let accepted = view.run_host_event(&mut event, |_| {
                    map.dispatch("editor", key, time, &mut sequence, |&command| {
                        trace.lock().unwrap().push(command);
                        true
                    })
                    .handled
                });
                let trace = std::mem::take(&mut *trace.lock().unwrap());
                if trace.is_empty() {
                    assert!(!accepted, "pass-through must not be accepted");
                }
                assert_eq!(
                    json!({"prevented": event.default_prevented(), "trace": trace}),
                    *expected.next().unwrap(),
                    "{}: {step}",
                    row["name"]
                );
            }
        }
        assert!(expected.next().is_none());
    }
}
