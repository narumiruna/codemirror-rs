use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Precedence,
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
        view::{
            EditorView, ViewException, ViewPlugin, ViewPluginType, ViewUpdate,
            events::{HostEvent, host_event_handler, host_event_observer},
            exception_sink,
        },
    },
};
use serde_json::{Value, json};

type Log = Arc<Mutex<Vec<Value>>>;
const DOC: [u16; 3] = [0xd800, b'x' as u16, 0xdc00];
const INPUT: [u16; 3] = [0xdc00, b'A' as u16, 0xd800];

struct Payload {
    value: u64,
    text: [u16; 3],
}

fn push(log: &Log, row: Value) {
    log.lock().unwrap().push(row);
}

struct Probe {
    name: &'static str,
    argument: &'static str,
    count: usize,
    updates: usize,
    log: Log,
}

impl ViewPlugin for Probe {
    fn update(&mut self, _: &ViewUpdate) -> Result<(), ViewException> {
        self.updates += 1;
        Ok(())
    }

    fn observe_host_event(
        &mut self,
        state: &EditorState,
        event: &HostEvent<'_>,
    ) -> Result<(), ViewException> {
        if event.name() != "fixture" {
            return Ok(());
        }
        assert_eq!(state.slice_doc(0..3).unwrap(), DOC);
        let payload = event.data::<Payload>().unwrap();
        assert_eq!(payload.text, INPUT);
        self.count += 1;
        push(
            &self.log,
            json!([
                self.name,
                "observe",
                self.argument,
                self.count,
                self.updates,
                event.default_prevented()
            ]),
        );
        if (self.name, payload.value) == ("a", 2) {
            return Err(ViewException::new("observer callback"));
        }
        Ok(())
    }

    fn handle_host_event(
        &mut self,
        _: &EditorState,
        event: &mut HostEvent<'_>,
    ) -> Result<bool, ViewException> {
        if event.name() != "fixture" {
            return Ok(false);
        }
        let value = event.data::<Payload>().unwrap().value;
        push(
            &self.log,
            json!([
                self.name,
                "handle",
                self.argument,
                self.count,
                self.updates,
                value
            ]),
        );
        match (self.name, value) {
            ("a", 2) => Err(ViewException::new("handler callback")),
            ("a", 4) => Ok(true),
            ("b", 3) => {
                event.prevent_default();
                Ok(false)
            }
            ("b", 5) => {
                event.prevent_default();
                Err(ViewException::new("canceled callback"))
            }
            _ => Ok(false),
        }
    }

    fn destroy(&mut self) -> Result<(), ViewException> {
        push(&self.log, json!([self.name, "destroy", self.count]));
        Ok(())
    }
}

fn define(name: &'static str, log: Log) -> ViewPluginType<&'static str, Probe> {
    ViewPluginType::define(move |_, &argument| {
        push(&log, json!([name, "create", argument]));
        Ok(Probe {
            name,
            argument,
            count: 0,
            updates: 0,
            log: log.clone(),
        })
    })
}

#[test]
fn routed_host_events_match_pinned_browser_callback_order() {
    let log = Log::default();
    let a = define("a", log.clone());
    let b = define("b", log.clone());
    let extensions = HashMap::from([
        ("a", a.of("first")),
        ("otherA", a.of("second")),
        ("b", b.of("kept")),
        (
            "obs",
            host_event_observer("fixture", {
                let log = log.clone();
                move |state, event| {
                    push(
                        &log,
                        json!([
                            "static",
                            "observe",
                            event.default_prevented(),
                            event.data::<Payload>().unwrap().text,
                            state.slice_doc(0..3).unwrap()
                        ]),
                    );
                    Ok(())
                }
            }),
        ),
        (
            "handle",
            host_event_handler("fixture", {
                let log = log.clone();
                move |_, event| {
                    push(
                        &log,
                        json!(["static", "handle", event.data::<Payload>().unwrap().value]),
                    );
                    Ok(false)
                }
            }),
        ),
        (
            "high",
            host_event_observer("fixture", {
                let log = log.clone();
                move |_, event| {
                    push(&log, json!(["high", "observe", event.default_prevented()]));
                    Ok(())
                }
            })
            .with_precedence(Precedence::High),
        ),
    ]);
    let slot = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&DOC),
        EditorSelection::single(0, 0),
        Extension::group([
            slot.of(Extension::default()),
            exception_sink({
                let log = log.clone();
                move |error| {
                    let expected = if error.message == "observer callback" {
                        "view event observer"
                    } else {
                        "view event handler"
                    };
                    assert_eq!(error.context, Some(expected));
                    push(&log, json!(["error", error.message]));
                }
            }),
        ]),
    )
    .unwrap();
    let mut view = Some(EditorView::new(state));
    for line in include_str!("fixtures/utf16_view_host_events.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let action = &row["action"];
        let result = match action[0].as_str().unwrap() {
            "configure" => {
                let next = Extension::group(
                    action[1]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|name| extensions[name.as_str().unwrap()].clone()),
                );
                view.as_mut()
                    .unwrap()
                    .dispatch(&[TransactionSpec {
                        effects: &[slot.reconfigure(next)],
                        ..TransactionSpec::default()
                    }])
                    .unwrap();
                Value::Null
            }
            "event" => {
                let payload = Payload {
                    value: action[1].as_u64().unwrap(),
                    text: INPUT,
                };
                let mut event = HostEvent::new(
                    action[4].as_str().unwrap_or("fixture"),
                    &payload,
                    action[2].as_bool().unwrap(),
                    action[3].as_bool().unwrap(),
                );
                let accepted = view.as_mut().unwrap().run_host_event(&mut event, |event| {
                    let value = event.data::<Payload>().unwrap().value;
                    push(&log, json!(["default", "handle", value]));
                    value != 6
                });
                json!([accepted, event.default_prevented()])
            }
            "drop" => {
                drop(view.take().unwrap());
                Value::Null
            }
            _ => panic!("unknown action: {action}"),
        };
        let actual = std::mem::take(&mut *log.lock().unwrap());
        assert_eq!(result, row["result"], "{action}");
        assert_eq!(json!(actual), row["logs"], "{action}");
    }
}

#[test]
fn a_destroyed_instance_no_longer_receives_routed_events() {
    struct FailsUpdate;
    impl ViewPlugin for FailsUpdate {
        fn update(&mut self, _: &ViewUpdate) -> Result<(), ViewException> {
            Err(ViewException::new("failed update"))
        }

        fn observe_host_event(
            &mut self,
            _: &EditorState,
            _: &HostEvent<'_>,
        ) -> Result<(), ViewException> {
            panic!("observer called on disabled plugin")
        }

        fn handle_host_event(
            &mut self,
            _: &EditorState,
            _: &mut HostEvent<'_>,
        ) -> Result<bool, ViewException> {
            panic!("handler called on disabled plugin")
        }
    }

    let kind = ViewPluginType::define(|_, &()| Ok(FailsUpdate));
    let state = EditorState::new_with_extensions(
        TextInput::Units(&DOC),
        EditorSelection::single(0, 0),
        kind.of(()),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    assert!(view.plugin(&kind).is_some());
    view.dispatch(&[TransactionSpec::default()]).unwrap();
    assert!(view.plugin(&kind).is_none());
    let mut event = HostEvent::new("fixture", &(), true, false);
    assert!(view.run_host_event(&mut event, |_| true));
    assert!(event.default_prevented());
}
