//! Regenerate with `node crates/history/tests/fixtures/history_replay_marker.mjs <archives>`.

use std::sync::{Arc, Mutex};

use codemirror_history::{History, inverted_effects, utf16 as history_units};
use codemirror_state::{
    AnnotationType, Change, ChangePermission, ChangeSet, ConfigurationError, EditorSelection,
    EditorState, Extension, HISTORY_INFER_SELECTION, READ_ONLY, StateEffectType, Transaction,
    TransactionCoordinates, TransactionFilterResult, TransactionValidation, change_filter,
    transaction_spec_filter, utf16 as units,
};
use serde_json::{Value, json};

#[derive(Clone, Default)]
struct Calls(Arc<Mutex<Vec<Value>>>);

impl Calls {
    fn push(&self, kind: &str, event: Option<&str>) {
        self.0.lock().unwrap().push(json!([kind, event]));
    }

    fn take(&self) -> Vec<Value> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

fn accepted(
    event: Option<&str>,
    time: Option<u64>,
    selection: bool,
    scroll: bool,
    effects: Vec<i32>,
) -> Value {
    let time = (event == Some("input.replaced")).then_some(time).flatten();
    json!({"event": event, "time": time, "selection": selection, "scroll": scroll, "effects": effects})
}

fn steps(row: &Value) -> impl Iterator<Item = (&Value, Value)> {
    row["steps"].as_array().unwrap().iter().map(|step| {
        let mut expected = step.clone();
        expected.as_object_mut().unwrap().remove("op");
        (&step["op"], expected)
    })
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/history_replay_marker.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn byte_offset(doc: &str, head: u64) -> usize {
    let mut units = 0;
    for (pos, ch) in doc.char_indices() {
        if units == head {
            return pos;
        }
        units += ch.len_utf16() as u64;
    }
    assert_eq!(units, head);
    doc.len()
}

#[test]
fn byte_selection_replay_matches_stock_marker_and_explicit_time() {
    for row in rows() {
        let drop = row["drop"] == true;
        let calls = Calls::default();
        let mark = StateEffectType::<i32>::new();
        let state = EditorState::with_extensions(
            row["doc"].as_str().unwrap(),
            Extension::group([
                READ_ONLY.of(true),
                EditorState::history_config(None, None),
                HISTORY_INFER_SELECTION.of(()),
                change_filter({
                    let calls = calls.clone();
                    move |_, tr| {
                        calls.push("permission", tr.user_event());
                        if tr.user_event() == Some("select.undo") {
                            ChangePermission::Reject
                        } else {
                            ChangePermission::Allow
                        }
                    }
                }),
                transaction_spec_filter({
                    let (calls, mark) = (calls.clone(), mark.clone());
                    move |start, tr| {
                        calls.push("filter", tr.user_event());
                        Ok(
                            if drop
                                && tr.user_event() == Some("select.undo")
                                && start.selection().main().head() == 5
                            {
                                TransactionFilterResult::Specs(vec![(
                                    TransactionCoordinates::Original,
                                    Transaction::default()
                                        .with_user_event("input.replaced")
                                        .with_time(1150)
                                        .with_add_to_history(false)
                                        .with_effects([mark.of(7)]),
                                )])
                            } else {
                                TransactionFilterResult::Transaction(tr)
                            },
                        )
                    }
                }),
                inverted_effects({
                    let (calls, mark) = (calls.clone(), mark.clone());
                    move |_, tr, _| {
                        calls.push("invert", tr.user_event());
                        tr.effects()
                            .iter()
                            .filter_map(|effect| effect.get(&mark).map(|n| mark.of(-n)))
                            .collect()
                    }
                }),
            ]),
        )
        .unwrap();
        let mut history = History::new(state);
        let summary =
            |tr: &Transaction, selected, scroll, effects: &[codemirror_state::StateEffect]| {
                accepted(
                    tr.user_event(),
                    tr.time(),
                    selected,
                    scroll,
                    effects
                        .iter()
                        .filter_map(|effect| effect.get(&mark).copied())
                        .collect(),
                )
            };
        for (i, (op, expected)) in steps(&row).enumerate() {
            let actual = if let Some(command) = op.as_str() {
                let result = match command {
                    "undo" => {
                        assert_eq!(history.undo_command(), None);
                        None
                    }
                    "redo" => {
                        assert_eq!(history.redo_command(), None);
                        None
                    }
                    "undoSelection" => history.undo_selection_reporting((), true),
                    "redoSelection" => history.redo_selection_reporting((), true),
                    _ => unreachable!(),
                };
                result.map(|(_, report)| {
                    summary(
                        report.replayed_transaction.as_ref().unwrap(),
                        report.selection_set,
                        report.scroll_into_view,
                        &report.effects,
                    )
                })
            } else {
                let doc = history.state().text().as_str();
                let tr = if let Some(insert) = op["insert"].as_str() {
                    Transaction::new(
                        ChangeSet::single(Change::new(doc.len()..doc.len(), insert)).unwrap(),
                    )
                } else {
                    let head = byte_offset(doc, op["head"].as_u64().unwrap());
                    Transaction::default()
                        .with_selection(EditorSelection::single(head, head))
                        .with_user_event("select.pointer")
                }
                .with_time(op["time"].as_u64().unwrap());
                let tr = history.state().filter_transaction(tr).unwrap();
                let result = summary(
                    &tr,
                    tr.selection().is_some(),
                    tr.scroll_into_view(),
                    tr.effects(),
                );
                history
                    .update_resolved_reporting(tr, (), |_| (None, ()), true)
                    .unwrap();
                Some(result)
            };
            let doc = history.state().text().as_str();
            let head = history.state().selection().main().head();
            assert_eq!(
                json!({"accepted": actual, "calls": calls.take(), "doc": doc,
                "head": doc[..head].encode_utf16().count(), "depth": [history.undo_depth(), history.redo_depth()],
                "canSelect": [history.can_undo_selection(), history.can_redo_selection()],
                "history": history.to_utf16_json().unwrap()}),
                expected,
                "drop={drop}, step {i}: {op}"
            );
        }
    }
}

fn unit_event(plan: &units::TransactionPlan) -> Option<&str> {
    plan.annotation(Transaction::user_event_annotation())
        .map(String::as_str)
}

#[test]
fn installed_lossless_selection_replay_matches_stock_marker_and_explicit_time() {
    use history_units::{
        HISTORY_FIELD, INVERTED_EFFECTS, InstalledEffectInverter, history_field_json,
    };
    let wire = history_field_json("history");
    for row in rows() {
        let drop = row["drop"] == true;
        let calls = Calls::default();
        let mark = units::StateEffectType::<i32>::new();
        let inverters: Arc<InstalledEffectInverter> = Arc::new({
            let (calls, mark) = (calls.clone(), mark.clone());
            move |tr| {
                calls.push("invert", unit_event(tr.transaction()));
                Ok(tr
                    .transaction()
                    .effects
                    .iter()
                    .filter_map(|effect| effect.get(&mark).map(|n| mark.of(-n)))
                    .collect())
            }
        });
        let config = units::StateConfig::default()
            .with_read_only(true)
            .with_change_filter({
                let calls = calls.clone();
                move |_, tr| {
                    calls.push("permission", unit_event(tr));
                    if unit_event(tr) == Some("select.undo") {
                        units::ChangePermission::Reject
                    } else {
                        units::ChangePermission::Allow
                    }
                }
            })
            .with_transaction_filter({
                let (calls, mark) = (calls.clone(), mark.clone());
                move |start, tr| {
                    calls.push("filter", unit_event(&tr));
                    Ok(
                        if drop
                            && unit_event(&tr) == Some("select.undo")
                            && start.selection().main().head() == 3
                        {
                            let mut fresh = units::TransactionPlan::new(units::ChangeSet::of(
                                start.text().len(),
                                [],
                            )?);
                            fresh.effects = vec![mark.of(7)];
                            fresh.annotations = vec![
                                Transaction::user_event_annotation().of("input.replaced".into()),
                                Transaction::time_annotation().of(1150),
                                Transaction::add_to_history_annotation().of(false),
                            ];
                            units::TransactionFilterResult::Specs(vec![(
                                TransactionCoordinates::Original,
                                fresh,
                            )])
                        } else {
                            units::TransactionFilterResult::Transaction(tr)
                        },
                    )
                }
            });
        let mut state = units::EditorState::new_with_extensions(
            units::TextInput::Units(
                &row["doc"]
                    .as_str()
                    .unwrap()
                    .encode_utf16()
                    .collect::<Vec<_>>(),
            ),
            units::EditorSelection::single(0, 0),
            units::Extension::group([
                config.into(),
                history_units::installed_history(Default::default()),
                INVERTED_EFFECTS.of(inverters),
            ]),
        )
        .unwrap();
        for (i, (op, expected)) in steps(&row).enumerate() {
            let start = state.clone();
            let candidate = if let Some(command) = op.as_str() {
                match command {
                    "undo" => history_units::undo(&start),
                    "redo" => history_units::redo(&start),
                    "undoSelection" => history_units::undo_selection(&start),
                    "redoSelection" => history_units::redo_selection(&start),
                    _ => unreachable!(),
                }
                .unwrap()
            } else {
                let (mut changes, mut selection) = (None, None);
                if let Some(insert) = op["insert"].as_str() {
                    let insert =
                        units::Text::from_units(&insert.encode_utf16().collect::<Vec<_>>())
                            .unwrap();
                    let end = start.text().len();
                    changes = Some(
                        units::ChangeSet::of(end, [units::Change::new(end..end, insert)]).unwrap(),
                    );
                } else {
                    let head = op["head"].as_u64().unwrap() as usize;
                    selection = Some(units::EditorSelection::single(head, head));
                }
                Some(
                    start
                        .prepare_transaction(&[units::TransactionSpec {
                            changes: changes.as_ref().map(units::TransactionChanges::Prepared),
                            selection: selection.as_ref(),
                            user_event: selection.is_some().then_some("select.pointer"),
                            annotations: &[
                                Transaction::time_annotation().of(op["time"].as_u64().unwrap())
                            ],
                            ..Default::default()
                        }])
                        .unwrap(),
                )
            };
            let actual = candidate.map(|candidate| {
                let checked = candidate.state().unwrap().clone();
                let plan = candidate.plan();
                let accepted = accepted(
                    unit_event(plan),
                    plan.annotation(Transaction::time_annotation()).copied(),
                    plan.selection.is_some(),
                    plan.scroll_into_view,
                    plan.effects
                        .iter()
                        .filter_map(|effect| effect.get(&mark).copied())
                        .collect(),
                );
                state = candidate.apply().unwrap().state;
                assert!(state.same_snapshot(&checked));
                accepted
            });
            let history = state.field(&HISTORY_FIELD).unwrap().unwrap();
            let fields: Value = serde_json::from_str(
                &state
                    .to_json_with_fields(std::slice::from_ref(&wire))
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(
                json!({"accepted": actual, "calls": calls.take(),
                "doc": String::from_utf16(&state.text().to_units()).unwrap(), "head": state.selection().main().head(),
                "depth": [history.undo_depth(), history.redo_depth()],
                "canSelect": [history.can_undo_selection(), history.can_redo_selection()],
                "history": fields["history"]}),
                expected,
                "drop={drop}, step {i}: {op}"
            );
        }
    }
}

#[test]
fn byte_checked_replacement_failure_keeps_selection_history_and_clock() {
    let reject = AnnotationType::with_validation(|_: &(), _, _, phase| {
        if matches!(phase, TransactionValidation::After(_)) {
            Err(ConfigurationError::InvalidFieldData)
        } else {
            Ok(())
        }
    });
    let filter = transaction_spec_filter(move |start, tr| {
        Ok(
            if tr.user_event() == Some("select.undo") && start.selection().main().head() == 1 {
                let edit = ChangeSet::single(Change::new(0..1, "X"))?;
                TransactionFilterResult::Specs(vec![(
                    TransactionCoordinates::Original,
                    Transaction::new(edit).with_annotation(reject.of(())),
                )])
            } else {
                TransactionFilterResult::Transaction(tr)
            },
        )
    });
    let mut history = History::new(EditorState::with_extensions("ab", filter).unwrap());
    let select = |at, time| {
        Transaction::default()
            .with_selection(EditorSelection::single(at, at))
            .with_user_event("select.pointer")
            .with_time(time)
    };
    history.update(select(1, 1000), (), |_| (None, ())).unwrap();
    let before = history.to_utf16_json().unwrap();
    assert!(history.undo_selection(()).is_none());
    assert_eq!(history.state().text().as_str(), "ab");
    assert_eq!(history.state().selection().main().head(), 1);
    assert_eq!(history.to_utf16_json().unwrap(), before);
    history.update(select(2, 1499), (), |_| (None, ())).unwrap();
    assert_eq!(history.undo_selection(()), Some(()));
    assert_eq!(history.state().selection().main().head(), 0);
}
