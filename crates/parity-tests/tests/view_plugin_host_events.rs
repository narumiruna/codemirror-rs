use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, Precedence, Transaction,
    view::{
        EditorView, ViewException, ViewPlugin, ViewPluginType, ViewUpdate,
        events::{HostEvent, host_event_handler, host_event_observer, run_host_event},
        exception_sink,
    },
};
use serde_json::{Value, json};

type Log = Arc<Mutex<Vec<Value>>>;

fn push(log: &Log, row: Value) {
    log.lock().unwrap().push(row);
}

struct Plugin {
    name: &'static str,
    argument: &'static str,
    count: usize,
    updates: usize,
    log: Log,
}

impl ViewPlugin for Plugin {
    fn update(&mut self, _: &ViewUpdate<'_>) {
        self.updates += 1;
    }

    fn observe_host_event(
        &mut self,
        _: &EditorState,
        event: &HostEvent<'_>,
    ) -> Result<(), ViewException> {
        if event.name() == "fixture" {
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
        let value = *event.data::<u64>().unwrap();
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
            ("a", 2) => Err(ViewException::new("a callback")),
            ("a", 4) => Ok(true),
            ("b", 3) => {
                event.prevent_default();
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    fn destroy(&mut self) {
        push(&self.log, json!([self.name, "destroy", self.count]));
    }
}

fn plugin(name: &'static str, log: &Log) -> ViewPluginType<&'static str, Plugin> {
    let log = log.clone();
    ViewPluginType::define(move |_, argument: &&'static str| {
        push(&log, json!([name, "create", argument]));
        Ok(Plugin {
            name,
            argument,
            count: 0,
            updates: 0,
            log: log.clone(),
        })
    })
}

fn observe(label: &'static str, log: &Log) -> Extension {
    let log = log.clone();
    host_event_observer("fixture", move |_, event| {
        push(&log, json!([label, "observe", event.default_prevented()]));
        Ok(())
    })
}

fn handle(log: &Log) -> Extension {
    let log = log.clone();
    host_event_handler("fixture", move |_, event| {
        push(
            &log,
            json!(["static", "handle", event.data::<u64>().unwrap()]),
        );
        Ok(false)
    })
}

#[test]
fn configured_hooks_share_precedence_and_instances_across_accepted_changes() {
    let log = Log::default();
    let a = plugin("a", &log);
    let b = plugin("b", &log);
    let extensions = HashMap::from([
        ("a", a.of("first")),
        ("otherA", a.of("second")),
        ("b", b.of("kept")),
        ("obs", observe("static", &log)),
        ("handle", handle(&log)),
        (
            "high",
            observe("high", &log).with_precedence(Precedence::High),
        ),
    ]);
    let slot = Compartment::new();
    let errors = log.clone();
    let state = EditorState::with_extensions(
        "doc",
        Extension::group([
            slot.of(Extension::default()),
            exception_sink(move |error| {
                assert_eq!(error.context, Some("view event handler"));
                push(&errors, json!(["error", error.message]));
            }),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    for line in include_str!("fixtures/view_plugin_host_events.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let action = &row["action"];
        let result = if action[0] == "configure" {
            let group = Extension::group(
                action[1]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|id| extensions[id.as_str().unwrap()].clone()),
            );
            view.update(
                Transaction::default().with_effects([slot.reconfigure(group)]),
                (),
                |_| (None, ()),
            )
            .unwrap();
            Value::Null
        } else {
            let value = action[1].as_u64().unwrap();
            let mut event = HostEvent::new("fixture", &value, true, action[2] == true);
            let accepted = view.run_host_event(&mut event, |event| {
                push(
                    &log,
                    json!(["default", "handle", event.data::<u64>().unwrap()]),
                );
                true
            });
            json!([accepted, event.default_prevented()])
        };
        assert_eq!(result, row["result"], "{action}");
        assert_eq!(
            json!(std::mem::take(&mut *log.lock().unwrap())),
            row["logs"],
            "{action}"
        );
    }
}

#[test]
fn state_only_dispatch_skips_instances_and_view_replacement_removes_direct_plugins() {
    let log = Log::default();
    let configured = plugin("a", &log);
    let state = EditorState::with_extensions(
        "doc",
        Extension::group([configured.of("first"), handle(&log)]),
    )
    .unwrap();
    let make = |name| HostEvent::new(name, &0u64, true, false);
    assert!(!run_host_event(&state, &mut make("fixture"), |_| false));
    assert_eq!(
        json!(std::mem::take(&mut *log.lock().unwrap())),
        json!([["static", "handle", 0]])
    );
    let mut view = EditorView::<()>::new(state);
    view.add_plugin(Plugin {
        name: "direct",
        argument: "host",
        count: 0,
        updates: 0,
        log: log.clone(),
    });
    let _ = std::mem::take(&mut *log.lock().unwrap());
    assert!(!view.run_host_event(&mut make("fixture"), |_| false));
    assert_eq!(
        json!(std::mem::take(&mut *log.lock().unwrap())),
        json!([
            ["a", "observe", "first", 1, 0, false],
            ["direct", "observe", "host", 1, 0, false],
            ["a", "handle", "first", 1, 0, 0],
            ["static", "handle", 0],
            ["direct", "handle", "host", 1, 0, 0],
        ])
    );
    view.set_state(EditorState::new("replacement"));
    assert_eq!(
        json!(std::mem::take(&mut *log.lock().unwrap())),
        json!([["a", "destroy", 1], ["direct", "destroy", 1]])
    );
    assert!(!view.run_host_event(&mut make("fixture"), |_| false));
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn a_disabled_plugin_no_longer_receives_native_events() {
    struct Broken(Plugin);
    impl ViewPlugin for Broken {
        fn try_update(&mut self, _: &ViewUpdate<'_>) -> Result<(), ViewException> {
            Err(ViewException::new("failed update"))
        }
        fn observe_host_event(
            &mut self,
            state: &EditorState,
            event: &HostEvent<'_>,
        ) -> Result<(), ViewException> {
            self.0.observe_host_event(state, event)
        }
        fn destroy(&mut self) {
            self.0.destroy();
        }
    }
    let log = Log::default();
    let observed = log.clone();
    let broken = ViewPluginType::define(move |_, &()| {
        Ok(Broken(Plugin {
            name: "broken",
            argument: "host",
            count: 0,
            updates: 0,
            log: observed.clone(),
        }))
    });
    let state =
        EditorState::with_extensions("doc", Extension::group([broken.of(()), handle(&log)]))
            .unwrap();
    let mut view = EditorView::<()>::new(state);
    let input = Transaction::new(ChangeSet::single(Change::new(0..0, "x")).unwrap());
    view.update(input, (), |_| (None, ())).unwrap();
    let mut event = HostEvent::new("fixture", &0u64, true, false);
    assert!(!view.run_host_event(&mut event, |_| false));
    assert_eq!(
        json!(*log.lock().unwrap()),
        json!([["broken", "destroy", 0], ["static", "handle", 0]])
    );
}
