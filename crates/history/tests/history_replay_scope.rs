//! Regenerate with `node crates/history/tests/fixtures/history_replay_scope.mjs <archives>`.

use std::sync::{Arc, Mutex};

use codemirror_history::{History, inverted_effects};
use codemirror_state::{
    Assoc, Change, ChangeSet, EditorSelection, EditorState, Extension, MapMode, StateEffectType,
    Transaction, TransactionExtension, transaction_extender, transaction_filter,
};
use serde_json::{Value, json};

type Calls = Arc<Mutex<Vec<Value>>>;

fn probe(calls: &Calls, hook: &str, state: &EditorState, tr: &Transaction) -> bool {
    let end = state.text().len();
    let new_end = tr.changes().desc(end).unwrap().new_length();
    let map = |pos| {
        tr.changes()
            .map_pos_mode(pos, Assoc::After, MapMode::Simple)
    };
    let at_end = map(end) == Some(new_end);
    let past_end = map(end + 1).is_some();
    calls.lock().unwrap().push(json!([hook, at_end, past_end]));
    at_end && !past_end
}

fn replay_case(case: &Value) {
    let calls = Calls::default();
    let marker = StateEffectType::<i32>::new();
    let observed = StateEffectType::<i32>::new();
    let state = EditorState::with_extensions(
        case["source"].as_str().unwrap(),
        Extension::group([
            EditorState::history_config(None, None),
            transaction_filter({
                let calls = calls.clone();
                move |state, tr| {
                    if matches!(tr.user_event(), Some("select.undo" | "select.redo")) {
                        probe(&calls, "filter", state, &tr);
                    }
                    Ok(tr)
                }
            }),
            transaction_extender({
                let (calls, observed) = (calls.clone(), observed.clone());
                move |state, tr| {
                    if matches!(
                        tr.user_event(),
                        Some("undo" | "redo" | "select.undo" | "select.redo")
                    ) && probe(&calls, "extender", state, tr)
                    {
                        TransactionExtension {
                            effects: vec![observed.of(1)],
                            ..TransactionExtension::default()
                        }
                    } else {
                        TransactionExtension::default()
                    }
                }
            }),
            inverted_effects({
                let marker = marker.clone();
                move |_, tr, _| {
                    tr.effects()
                        .iter()
                        .filter_map(|effect| effect.get(&marker).map(|value| marker.of(-value)))
                        .collect()
                }
            }),
        ]),
    )
    .unwrap();
    let mut history = History::new(state);
    let initial = match case["kind"].as_str().unwrap() {
        "effect" => Transaction::default().with_effects([marker.of(7)]),
        "selection" => {
            let end = history.state().text().len();
            Transaction::default().with_selection(EditorSelection::single(end, end))
        }
        "edit" => Transaction::new(ChangeSet::single(Change::new(0..1, "XY")).unwrap()),
        other => panic!("unknown case {other}"),
    };
    history
        .update(initial.with_time(1000), (), |_| (None, ()))
        .unwrap();
    for step in case["steps"].as_array().unwrap() {
        let command = step["command"].as_str().unwrap();
        let (_, report) = match command {
            "undo" => history.undo_reporting(true),
            "redo" => history.redo_reporting(true),
            "undoSelection" => history.undo_selection_reporting((), true),
            "redoSelection" => history.redo_selection_reporting((), true),
            other => panic!("unknown command {other}"),
        }
        .unwrap();
        let tx = report.replayed_transaction.unwrap();
        let effects = report
            .effects
            .iter()
            .map(|effect| {
                if let Some(value) = effect.get(&marker) {
                    json!(["marker", value])
                } else {
                    json!(["observed", effect.get(&observed).unwrap()])
                }
            })
            .collect::<Vec<_>>();
        let actual = json!({
            "command": command,
            "accepted": {"event": tx.user_event(), "effects": effects},
            "doc": history.state().text().as_str(), "head": history.state().selection().main().head(),
            "depth": [history.undo_depth(), history.redo_depth()],
            "canSelect": [history.can_undo_selection(), history.can_redo_selection()],
            "calls": std::mem::take(&mut *calls.lock().unwrap()),
        });
        assert_eq!(&actual, step, "{}: {command}", case["kind"]);
    }
}

fn run_case(kind: &str) {
    let case = include_str!("fixtures/history_replay_scope.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap())
        .find(|case| case["kind"] == kind)
        .unwrap();
    replay_case(&case);
}

#[test]
fn effect_only_replay_is_bound_before_extenders() {
    run_case("effect");
}

#[test]
fn selection_replay_is_bound_before_filters_and_extenders() {
    run_case("selection");
}

#[test]
fn edit_replay_is_bound_to_the_start_document_not_the_result() {
    run_case("edit");
}
