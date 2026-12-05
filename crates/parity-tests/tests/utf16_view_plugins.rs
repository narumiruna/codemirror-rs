use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Precedence, Transaction,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, PhraseMap,
        StateConfig, Text, TextInput, TransactionChanges, TransactionSpec,
        view::{
            EditorView, ViewException, ViewPlugin, ViewPluginType, ViewUpdate, exception_sink,
            update_listener,
        },
    },
};
use serde_json::{Value, json};

type Trace = Arc<Mutex<Vec<Value>>>;

struct Probe {
    label: &'static str,
    count: usize,
    trace: Trace,
}

impl ViewPlugin for Probe {
    fn update(&mut self, report: &ViewUpdate) -> Result<(), ViewException> {
        let event = events(report).next().flatten();
        self.count += 1;
        self.trace.lock().unwrap().push(json!([
            "update",
            self.label,
            event,
            self.count,
            report.state().selection().main().head()
        ]));
        if self.label == "risky" && event.map(String::as_str) == Some("crash") {
            return Err(ViewException::new("update problem"));
        }
        Ok(())
    }

    fn destroy(&mut self) -> Result<(), ViewException> {
        self.trace
            .lock()
            .unwrap()
            .push(json!(["destroy", self.label]));
        if self.label == "risky" {
            return Err(ViewException::new("destroy problem"));
        }
        Ok(())
    }
}

fn events(report: &ViewUpdate) -> impl Iterator<Item = Option<&String>> {
    report.transactions().iter().map(|step| {
        step.transaction()
            .annotation(Transaction::user_event_annotation())
    })
}

fn define(trace: Trace) -> ViewPluginType<&'static str, Probe> {
    ViewPluginType::define(move |context, &label| {
        let state = context.state;
        trace.lock().unwrap().push(json!([
            "create",
            label,
            state.selection().main().head(),
            state.slice_doc(0..1).unwrap()[0]
        ]));
        assert!(!context.focused);
        assert_eq!(context.viewport.interval(), 0..state.text().len());
        if label == "broken" {
            return Err(ViewException::new("constructor problem"));
        }
        Ok(Probe {
            label,
            count: 0,
            trace: trace.clone(),
        })
    })
}

fn state(extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&[0xd800, 97, 0xdc00]),
        EditorSelection::single(1, 1),
        extension,
    )
    .unwrap()
}

#[test]
fn plugin_definitions_keep_the_pinned_binding_and_lifecycle_order() {
    let trace = Trace::default();
    let primary = define(trace.clone());
    let other = define(trace.clone());
    let slot = Compartment::new();
    let phrases = Compartment::new();
    let first = primary.of("first");
    let shadow = primary.of("shadow");
    let broken = primary.of("broken");
    let risky = primary.of("risky");
    let state = state(Extension::group([
        slot.of(first.clone()),
        other.of("other"),
        phrases.of(Extension::default()),
        exception_sink({
            let trace = trace.clone();
            move |error| trace.lock().unwrap().push(json!(["sink", error.message]))
        }),
        update_listener({
            let trace = trace.clone();
            move |report| {
                trace.lock().unwrap().push(json!([
                    "listener",
                    events(report).collect::<Vec<_>>(),
                    report.state().selection().main().head()
                ]));
                Ok(())
            }
        }),
    ]));
    let mut view = Some(EditorView::new(state));
    for line in include_str!("fixtures/utf16_view_plugins.jsonl").lines() {
        let oracle: Value = serde_json::from_str(line).unwrap();
        let name = oracle["name"].as_str().unwrap();
        if name == "destroy view" {
            drop(view.take().unwrap());
        } else if name != "initial" {
            let view = view.as_mut().unwrap();
            let effect = match name {
                "ignore lower duplicate" => Some(slot.reconfigure(Extension::group([
                    first.clone(),
                    shadow.clone().with_precedence(Precedence::Low),
                ]))),
                "choose higher duplicate" => Some(slot.reconfigure(Extension::group([
                    first.clone(),
                    shadow.clone().with_precedence(Precedence::High),
                ]))),
                "keep the same binding" => Some(slot.reconfigure(shadow.clone())),
                "constructor fails" => Some(slot.reconfigure(broken.clone())),
                "install risky binding" => Some(slot.reconfigure(risky.clone())),
                "phrase change resets plugins" => Some(
                    phrases.reconfigure(
                        StateConfig::default()
                            .with_phrases(Arc::new(PhraseMap::from([(vec![120], vec![121])]))),
                    ),
                ),
                "removal sends destroy exception" => Some(slot.reconfigure(Extension::default())),
                _ => None,
            };
            let len = view.state().text().len();
            if name == "explicit set state" {
                let next = view
                    .state()
                    .update(
                        &ChangeSet::of(len, []).unwrap(),
                        Some(EditorSelection::single(2, 2)),
                    )
                    .unwrap()
                    .state;
                view.set_state(next);
            } else {
                let changes = (name == "edit").then(|| {
                    ChangeSet::of(
                        len,
                        [Change::new(1..2, Text::from_lines(&[&[65]]).unwrap())],
                    )
                    .unwrap()
                });
                let event = match name {
                    "edit" => Some("input.type"),
                    "update fails" => Some("crash"),
                    "constructor stays disabled"
                    | "update stays disabled"
                    | "update after reset" => Some("test"),
                    _ => None,
                };
                view.dispatch(&[TransactionSpec {
                    user_event: event,
                    effects: effect.as_slice(),
                    changes: changes.as_ref().map(TransactionChanges::Prepared),
                    ..TransactionSpec::default()
                }])
                .unwrap();
            }
        }
        let current = |kind| {
            view.as_ref()
                .and_then(|view| view.plugin(kind))
                .map(|plugin: &Probe| json!([plugin.label, plugin.count]))
        };
        assert_eq!(
            json!(current(&primary)),
            oracle["primary"],
            "{name}: primary value"
        );
        assert_eq!(
            json!(current(&other)),
            oracle["other"],
            "{name}: other value"
        );
        assert_eq!(
            json!(std::mem::take(&mut *trace.lock().unwrap())),
            oracle["log"],
            "{name}: callbacks"
        );
    }
}

#[test]
fn views_of_the_same_snapshot_do_not_share_plugin_instances() {
    let kind = define(Trace::default());
    let state = state(kind.of("shared"));
    let mut first = EditorView::new(state.clone());
    let second = EditorView::new(state);
    first.dispatch(&[TransactionSpec::default()]).unwrap();
    assert_eq!(first.plugin(&kind).unwrap().count, 1);
    assert_eq!(second.plugin(&kind).unwrap().count, 0);
}
