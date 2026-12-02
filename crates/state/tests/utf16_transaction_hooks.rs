use std::sync::{Arc, Mutex};

use codemirror_state::{
    AnnotationType, Assoc, EditError, MapMode, Transaction as ByteTransaction,
    TransactionCoordinates::{Original, Sequential},
    utf16::{
        ChangePermission, ChangeSet, EditorSelection, EditorState, StateConfig, StateEffect,
        StateEffectType, Text, TextInput, TransactionChanges, TransactionExtension,
        TransactionFilterResult, TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

#[derive(Clone)]
struct Position(&'static str, usize, MapMode);

#[derive(Clone)]
struct Trace {
    entries: Arc<Mutex<Vec<Value>>>,
    custom: AnnotationType<&'static str>,
    position: StateEffectType<Position>,
    marker: StateEffectType<&'static str>,
}

impl Trace {
    fn new() -> Self {
        let entries = Arc::new(Mutex::new(Vec::new()));
        let output = entries.clone();
        Self {
            entries,
            custom: AnnotationType::new(),
            position: StateEffectType::with_mapping(move |pos: &Position, changes| {
                let Position(label, at, mode) = *pos;
                let target = changes.map_pos(at, Assoc::Before, mode);
                output.lock().unwrap().push(json!([
                    "map",
                    label,
                    at,
                    changes.length(),
                    changes.new_length(),
                    target
                ]));
                target.map(|target| Position(label, target, mode))
            }),
            marker: StateEffectType::new(),
        }
    }

    fn effects(&self, effects: &[StateEffect]) -> Vec<Value> {
        effects
            .iter()
            .map(|effect| match effect.get(&self.position) {
                Some(Position(label, at, mode)) => json!([label, at, *mode as u8]),
                None => json!(effect.get(&self.marker).unwrap()),
            })
            .collect()
    }

    fn describe(&self, start: &EditorState, plan: &TransactionPlan) -> Value {
        json!({
            "changes": plan.changes.to_json(),
            "doc": plan.new_doc(start).unwrap().to_json(),
            "selection": plan.new_selection(start).unwrap().to_json(),
            "effects": self.effects(&plan.effects),
            "custom": plan.annotation(&self.custom),
            "time": plan.annotation(ByteTransaction::time_annotation()),
            "event": plan.annotation(ByteTransaction::user_event_annotation()),
            "scroll": plan.scroll_into_view,
        })
    }

    fn observe(&self, label: &str, start: &EditorState, plan: &TransactionPlan) {
        let value = self.describe(start, plan);
        self.entries.lock().unwrap().push(json!([label, value]));
    }

    fn replacement(&self) -> TransactionPlan {
        TransactionPlan {
            effects: vec![
                self.position
                    .of(Position("replacement", 2, MapMode::Simple)),
            ],
            annotations: vec![
                self.custom.of("replacement"),
                ByteTransaction::time_annotation().of(21),
            ],
            ..TransactionPlan::new(change_set(r#"[2,[1,"\udc00"],4]"#))
        }
    }

    fn config(&self, scenario: String) -> StateConfig {
        let (change, first, last, extend_first, extend_last) = (
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
        );
        let change_scenario = scenario.clone();
        StateConfig::default()
            .with_change_filter(move |start, plan| {
                change.observe("change", start, plan);
                match change_scenario.as_str() {
                    "reject" => ChangePermission::Reject,
                    "protect" => ChangePermission::Protect(std::iter::once(1..4).collect()),
                    "empty protection" => ChangePermission::Protect(Vec::new()),
                    _ => ChangePermission::Allow,
                }
            })
            .with_transaction_filter(move |start, plan| {
                first.observe("filter-first", start, &plan);
                Ok(TransactionFilterResult::Transaction(plan))
            })
            .with_transaction_filter(move |start, plan| {
                last.observe("filter-last", start, &plan);
                Ok(match scenario.as_str() {
                    "fresh specs" => TransactionFilterResult::Specs(vec![
                        (Original, last.replacement()),
                        (
                            Sequential,
                            TransactionPlan {
                                selection: Some(EditorSelection::single(1, 1)),
                                effects: vec![last.position.of(Position(
                                    "replacement-sequential",
                                    2,
                                    MapMode::Simple,
                                ))],
                                ..TransactionPlan::new(change_set(r#"[[0,"Q"],7]"#))
                            },
                        ),
                    ]),
                    "concrete" => TransactionFilterResult::Transaction(last.replacement()),
                    _ => TransactionFilterResult::Transaction(plan),
                })
            })
            .with_transaction_extender(move |start, plan| {
                extend_first.observe("extend-first", start, plan);
                TransactionExtension {
                    effects: vec![extend_first.position.of(Position(
                        "extra-first",
                        1,
                        MapMode::Simple,
                    ))],
                    annotations: vec![extend_first.custom.of("extender")],
                    ..TransactionExtension::default()
                }
            })
            .with_transaction_extender(move |start, plan| {
                extend_last.observe("extend-last", start, plan);
                TransactionExtension {
                    effects: vec![extend_last.marker.of("extra-last")],
                    scroll_into_view: true,
                    ..TransactionExtension::default()
                }
            })
    }
}

fn change_set(wire: &str) -> ChangeSet {
    ChangeSet::from_json(wire).unwrap()
}

#[test]
fn hooks_and_metadata_match_pinned_lossless_transactions() {
    let text = Text::from_json(r#"["a😀b","\ud800z"]"#).unwrap();
    let first = change_set(r#"[[0,"X"],7]"#);
    let original = change_set(r#"[2,[2,"\udfff"],3]"#);
    let sequential = change_set(r#"[[0,"YZ"],7]"#);
    let selection = EditorSelection::single(2, 2);
    for line in include_str!("fixtures/utf16_transaction_hooks.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let scenario = case["scenario"].as_str().unwrap();
        let trace = Trace::new();
        let start = EditorState::new_with_config(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            trace.config(scenario.into()),
        )
        .unwrap();
        let plan = start
            .resolve_transaction(&[
                TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&first)),
                    effects: &[
                        trace.position.of(Position("early", 4, MapMode::TrackDel)),
                        trace.marker.of("early-marker"),
                    ],
                    annotations: &[
                        trace.custom.of("first"),
                        ByteTransaction::time_annotation().of(14),
                    ],
                    user_event: Some("input.type"),
                    ..TransactionSpec::default()
                },
                TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&original)),
                    effects: &[trace.position.of(Position("original", 2, MapMode::Simple))],
                    annotations: &[
                        trace.custom.of("second"),
                        ByteTransaction::time_annotation().of(99),
                    ],
                    user_event: Some("replace"),
                    ..TransactionSpec::default()
                },
                TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&sequential)),
                    effects: &[trace
                        .position
                        .of(Position("sequential", 5, MapMode::Simple))],
                    selection: Some(&selection),
                    sequential: true,
                    unfiltered: scenario == "unfiltered",
                    ..TransactionSpec::default()
                },
            ])
            .unwrap();
        assert_eq!(trace.describe(&start, &plan), case["result"], "{scenario}");
        let accepted = plan.apply(&start).unwrap();
        assert_eq!(
            json!(trace.effects(&accepted.effects)),
            case["result"]["effects"],
            "{scenario}"
        );
        assert_eq!(
            json!(accepted.annotation(&trace.custom)),
            case["result"]["custom"],
            "{scenario}"
        );
        assert_eq!(
            json!(accepted.scroll_into_view),
            case["result"]["scroll"],
            "{scenario}"
        );
        assert_eq!(
            json!(*trace.entries.lock().unwrap()),
            case["trace"],
            "{scenario}"
        );
        assert_eq!(
            accepted.inverse.apply(accepted.state.text()).unwrap(),
            text,
            "{scenario}"
        );
    }
}

#[test]
fn invalid_replacements_do_not_reach_later_hooks() {
    let start = EditorState::new_with_config(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(0, 0),
        StateConfig::default()
            .with_transaction_filter(|_, _| panic!("invalid replacement reached the next filter"))
            .with_transaction_filter(|_, _| {
                let changes = ChangeSet::of(0, [])?;
                Ok(TransactionFilterResult::Transaction(TransactionPlan::new(
                    changes,
                )))
            })
            .with_transaction_extender(|_, _| panic!("invalid replacement reached the extender")),
    )
    .unwrap();
    assert!(matches!(
        start.resolve_transaction(&[]),
        Err(EditError::MismatchedLength)
    ));
    assert_eq!(start.text().to_json(), r#"["\ud800"]"#);
}
