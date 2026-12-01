use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditorState, Extension, Precedence,
    view::{
        ViewException,
        events::{HostEvent, host_event_handler, host_event_observer, run_host_event},
        exception_sink,
    },
};
use serde_json::{Value, json};

type Log = Arc<Mutex<Vec<Value>>>;

fn record(log: &Log, id: &str, event: &HostEvent<'_>) {
    assert_eq!(event.name(), "fixture");
    let value = event.data::<u64>().expect("host supplied a counter");
    assert!(event.data::<String>().is_none());
    log.lock()
        .unwrap()
        .push(json!([id, value, event.default_prevented()]));
}

#[test]
fn routed_event_callbacks_follow_pinned_precedence_and_cancellation() {
    for line in include_str!("fixtures/view_host_events.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let log = Log::default();
        let errors = log.clone();
        let hooks = row["hooks"].as_array().unwrap().iter().map(|hook| {
            let id = hook[1].as_str().unwrap().to_owned();
            let action = hook[2].as_str().unwrap().to_owned();
            let event = hook[4].as_str().unwrap_or("fixture");
            let log = log.clone();
            let extension = if hook[0] == "observe" {
                host_event_observer(event, move |state, event| {
                    assert_eq!(state.text().as_str(), "snapshot");
                    record(&log, &id, event);
                    if action == "error" {
                        Err(ViewException::new(&id))
                    } else {
                        Ok(())
                    }
                })
            } else {
                host_event_handler(event, move |state, event| {
                    assert_eq!(state.text().as_str(), "snapshot");
                    record(&log, &id, event);
                    if action.starts_with("cancel") {
                        event.prevent_default();
                    }
                    if action.ends_with("error") {
                        Err(ViewException::new(&id))
                    } else {
                        Ok(action == "accept")
                    }
                })
            };
            match hook[3].as_str() {
                Some("high") => extension.with_precedence(Precedence::High),
                Some("low") => extension.with_precedence(Precedence::Low),
                _ => extension,
            }
        });
        let state = EditorState::with_extensions(
            "snapshot",
            Extension::group(
                std::iter::once(exception_sink(move |err| {
                    assert!(matches!(
                        err.context,
                        Some("view event observer" | "view event handler")
                    ));
                    errors.lock().unwrap().push(json!(["error", err.message]));
                }))
                .chain(hooks),
            ),
        )
        .unwrap();
        for (step, expected) in row["events"]
            .as_array()
            .unwrap()
            .iter()
            .zip(row["results"].as_array().unwrap())
        {
            let value = step[2].as_u64().unwrap();
            let mut event = HostEvent::new("fixture", &value, step[0] == true, step[1] == true);
            assert_eq!(json!(event.cancelable()), step[0]);
            let accepted = run_host_event(&state, &mut event, |event| {
                record(&log, "default", event);
                true
            });
            let callbacks = std::mem::take(&mut *log.lock().unwrap());
            assert_eq!(
                json!({"accepted": accepted, "prevented": event.default_prevented(), "log": callbacks}),
                *expected,
                "{name}: {step}"
            );
        }
    }
}
