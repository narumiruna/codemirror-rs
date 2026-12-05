use std::sync::{Arc, Mutex};

use codemirror_history::utf16::History;
use codemirror_state::{
    AnnotationType, Assoc, EditError, HistoryIsolation, MapMode, Transaction as ByteTransaction,
    utf16::{
        ChangePermission, ChangeSet, EditorSelection, EditorState, EffectMapping, StateConfig,
        StateEffect, StateEffectType, Text, TextInput, TransactionChanges, TransactionExtension,
        TransactionFilterResult, TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

#[derive(Clone)]
struct Trace {
    calls: Arc<Mutex<Vec<Value>>>,
    point: StateEffectType<(usize, i32)>,
    tag: AnnotationType<&'static str>,
}

fn changes(wire: &str) -> ChangeSet {
    ChangeSet::from_json(wire).unwrap()
}

fn event(plan: &TransactionPlan) -> Option<&str> {
    plan.annotation(ByteTransaction::user_event_annotation())
        .map(String::as_str)
}

impl Trace {
    fn new() -> Self {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let output = calls.clone();
        Self {
            calls,
            point: StateEffectType::with_effect_mapping(move |&(at, delta), mapping| {
                let desc = mapping.desc();
                let wire = match mapping {
                    EffectMapping::Full(changes) => Some(changes.to_json()),
                    EffectMapping::Description(_) => None,
                };
                let mapped = desc.map_pos(at, Assoc::Before, MapMode::TrackDel);
                output.lock().unwrap().push(json!([
                    "map",
                    at,
                    delta,
                    desc.length(),
                    desc.new_length(),
                    mapped,
                    wire,
                ]));
                mapped.map(|at| (at, delta))
            }),
            tag: AnnotationType::new(),
        }
    }

    fn points(&self, effects: &[StateEffect]) -> Vec<(usize, i32)> {
        effects
            .iter()
            .filter_map(|effect| effect.get(&self.point).copied())
            .collect()
    }

    fn push(&self, value: Value) {
        self.calls.lock().unwrap().push(value);
    }

    fn state_config(&self, name: &str) -> StateConfig {
        let name = name.to_owned();
        let (change, filter, extender) = (self.clone(), self.clone(), self.clone());
        StateConfig::default()
            .with_change_filter(move |_, plan| {
                change.push(json!([
                    "change filter",
                    event(plan),
                    plan.changes.to_json()
                ]));
                if event(plan) == Some("input.protected") {
                    ChangePermission::Protect(std::iter::once(1..3).collect())
                } else {
                    ChangePermission::Allow
                }
            })
            .with_transaction_filter(move |_, mut plan| {
                let user_event = event(&plan);
                filter.push(json!([
                    "transaction filter",
                    user_event,
                    plan.changes.to_json()
                ]));
                if user_event == Some("select.undo") {
                    match name.as_str() {
                        "selection replay becomes a same-text edit" => {
                            plan.changes = changes(r#"[[1,"a"],6]"#);
                        }
                        "fresh selection-filter specs omit the replay marker" => {
                            let replacement = TransactionPlan {
                                annotations: vec![
                                    ByteTransaction::time_annotation().of(107),
                                    ByteTransaction::user_event_annotation()
                                        .of("input.other".into()),
                                ],
                                ..TransactionPlan::new(changes(r#"[1,[1,"\ud800"],5]"#))
                            };
                            return Ok(TransactionFilterResult::Specs(vec![(
                                codemirror_state::TransactionCoordinates::Original,
                                replacement,
                            )]));
                        }
                        _ => {}
                    }
                }
                Ok(TransactionFilterResult::Transaction(plan))
            })
            .with_transaction_extender(move |_, plan| {
                extender.push(json!([
                    "extender",
                    event(plan),
                    plan.changes.to_json(),
                    extender.points(&plan.effects)
                ]));
                TransactionExtension {
                    annotations: vec![extender.tag.of("extended")],
                    ..TransactionExtension::default()
                }
            })
    }

    fn attach_history(&self, mut history: History) -> History {
        let first = self.clone();
        history.add_inverter(move |start, plan, applied| {
            let points = first.points(&plan.effects);
            first.push(json!([
                "invert first",
                event(plan),
                plan.changes.to_json(),
                start.text().to_json(),
                applied.state.text().to_json(),
                points,
            ]));
            points
                .into_iter()
                .map(|(at, delta)| first.point.of((at, -delta)))
                .collect()
        });
        let second = self.clone();
        history.add_inverter(move |_, plan, _| {
            second.push(json!(["invert second", event(plan)]));
            Vec::new()
        });
        history
    }
}

#[test]
fn history_dispatch_and_replay_match_pinned_callbacks_and_effects() {
    for line in include_str!("fixtures/history_unit_dispatch.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let trace = Trace::new();
        let doc = Text::from_json(row["doc"].as_str().unwrap()).unwrap();
        let initial = EditorSelection::from_json(row["initial"].as_str().unwrap()).unwrap();
        let state = EditorState::new_with_config(
            TextInput::Text(&doc),
            initial,
            trace
                .state_config(name)
                .with_read_only(row["readOnly"] == true),
        )
        .unwrap();
        let mut history = trace.attach_history(History::new(state));
        for (index, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let input = &step["input"];
            let update = if let Some(operation) = input.as_str() {
                match operation {
                    "undo" => history.undo_transaction(),
                    "redo" => history.redo_transaction(),
                    "undoSelection" => history.undo_selection_transaction(),
                    "redoSelection" => history.redo_selection_transaction(),
                    "restore" => {
                        let restored =
                            History::from_json(history.state().clone(), &history.to_json())
                                .unwrap();
                        history = trace.attach_history(restored);
                        Ok(None)
                    }
                    _ => unreachable!(),
                }
            } else {
                let change = changes(input["changes"].as_str().unwrap());
                let selection = serde_json::from_value::<Option<usize>>(input["selection"].clone())
                    .unwrap()
                    .map(|at| EditorSelection::single(at, at));
                let points =
                    serde_json::from_value::<Option<Vec<(usize, i32)>>>(input["effects"].clone())
                        .unwrap();
                let effects = points
                    .into_iter()
                    .flatten()
                    .map(|value| trace.point.of(value))
                    .collect::<Vec<_>>();
                let mut annotations =
                    vec![ByteTransaction::time_annotation().of(input["time"].as_u64().unwrap())];
                if input["unrecorded"] == true {
                    annotations.push(ByteTransaction::add_to_history_annotation().of(false));
                }
                if input["isolate"] == "before" {
                    annotations.push(
                        ByteTransaction::history_isolation_annotation()
                            .of(HistoryIsolation::Before),
                    );
                }
                history
                    .dispatch(&[TransactionSpec {
                        changes: Some(TransactionChanges::Prepared(&change)),
                        selection: selection.as_ref(),
                        effects: &effects,
                        annotations: &annotations,
                        user_event: input["event"].as_str(),
                        ..TransactionSpec::default()
                    }])
                    .map(Some)
            }
            .unwrap_or_else(|error| panic!("{name}, step {index}: {error:?}"));
            let accepted = update.map(|update| {
                let tr = update.transaction;
                assert_eq!(&tr.state, history.state());
                json!({
                    "changes": update.changes.to_json(), "inverse": tr.inverse.to_json(),
                    "event": tr.annotation(ByteTransaction::user_event_annotation()),
                    "points": trace.points(&tr.effects), "scroll": tr.scroll_into_view,
                    "tag": tr.annotation(&trace.tag),
                })
            });
            assert_eq!(
                json!(accepted),
                step["accepted"],
                "{name}, step {index}: accepted"
            );
            let calls = std::mem::take(&mut *trace.calls.lock().unwrap());
            assert_eq!(json!(calls), step["calls"], "{name}, step {index}: calls");
            assert_eq!(
                history.state().text().to_json(),
                step["doc"],
                "{name}, step {index}: text"
            );
            assert_eq!(
                history.state().selection().to_json(),
                step["selection"],
                "{name}, step {index}: selection"
            );
            assert_eq!(
                json!([history.undo_depth(), history.redo_depth()]),
                step["depths"],
                "{name}, step {index}: depths"
            );
            assert_eq!(
                history.to_json(),
                step["history"],
                "{name}, step {index}: wire"
            );
        }
    }
}

#[test]
fn invalid_selection_replay_leaves_both_branches_unchanged() {
    let config = StateConfig::default().with_transaction_filter(|_, plan| {
        let plan = if event(&plan) == Some("select.undo") {
            TransactionPlan::new(ChangeSet::of(0, [])?)
        } else {
            plan
        };
        Ok(TransactionFilterResult::Transaction(plan))
    });
    let start = EditorState::new_with_config(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(0, 0),
        config,
    )
    .unwrap();
    let mut history = History::new(start);
    history
        .dispatch(&[TransactionSpec {
            selection: Some(&EditorSelection::single(1, 1)),
            ..TransactionSpec::default()
        }])
        .unwrap();
    let before = history.state().clone();
    let wire = history.to_json();
    assert!(matches!(
        history.undo_selection_transaction(),
        Err(EditError::MismatchedLength)
    ));
    assert_eq!(history.state(), &before);
    assert_eq!(history.to_json(), wire);
}
