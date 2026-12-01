//! Replay against SHA-512-pinned CodeMirror commands 6.11.2 and state 6.7.6.
//! Regenerate with `node crates/history/tests/fixtures/history_configured_effects.mjs <archives>`.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_history::{History, inverted_effects};
use codemirror_state::{
    Assoc, Change, ChangeSet, EditorState, Extension, MapMode, StateEffectType, Transaction,
};
use serde_json::{Value, json};

fn in_bounds(transaction: &Transaction, pos: usize) -> bool {
    transaction
        .changes()
        .map_pos_mode(pos, Assoc::After, MapMode::Simple)
        .is_some()
}

fn replay_case(case: &Value) {
    let marker = StateEffectType::with_mapping(|pos, changes| {
        changes.map_pos(*pos, Assoc::After, MapMode::Simple)
    });
    let calls: Arc<Mutex<Vec<Value>>> = Arc::default();
    let join = EditorState::history_join_to_event({
        let (marker, calls) = (marker.clone(), calls.clone());
        move |tr, adjacent| {
            let Some(pos) = tr.effects().iter().find_map(|effect| effect.get(&marker)) else {
                return adjacent;
            };
            let valid = in_bounds(tr, *pos);
            calls
                .lock()
                .unwrap()
                .push(json!(["join", tr.user_event(), valid, adjacent]));
            valid
        }
    });
    let invert = inverted_effects({
        let (marker, calls) = (marker.clone(), calls.clone());
        let guard = case["guard"].as_bool().unwrap();
        move |_, tr, _| {
            tr.effects()
                .iter()
                .filter_map(|effect| {
                    let valid = in_bounds(tr, *effect.get(&marker)?);
                    calls
                        .lock()
                        .unwrap()
                        .push(json!(["invert", tr.user_event(), valid]));
                    (!guard || valid).then(|| effect.clone())
                })
                .collect()
        }
    });
    let state = EditorState::with_extensions(
        case["doc"].as_str().unwrap(),
        Extension::group([join, invert]),
    )
    .unwrap();
    let mut history = History::new(state);
    for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
        let command = &step["command"];
        let report = match command.as_str() {
            Some("undo") => history.undo_reporting(true),
            Some("redo") => history.redo_reporting(true),
            Some(other) => panic!("unknown replay command: {other}"),
            None => {
                let changes = match command["insert"].as_str() {
                    Some(insert) => ChangeSet::single(Change::new(0..0, insert)).unwrap(),
                    // Model identity changes prepared by a transaction filter.
                    None => {
                        ChangeSet::default()
                            .into_scoped(history.state().text().len())
                            .unwrap()
                            .0
                    }
                };
                let mut transaction = Transaction::new(changes)
                    .with_user_event("input.type")
                    .with_time(1000 + i as u64)
                    .with_add_to_history(command["unrecorded"].as_bool() != Some(true));
                if let Some(pos) = command["point"].as_u64() {
                    transaction = transaction.with_effects([marker.of(pos.try_into().unwrap())]);
                }
                history.update(transaction, (), |_| (None, ())).unwrap();
                None
            }
        };
        let replay = report.map(|(_, report)| {
            report
                .effects
                .iter()
                .map(|effect| *effect.get(&marker).unwrap())
                .collect::<Vec<_>>()
        });
        let result = json!({
            "doc": history.state().text().as_str(),
            "depth": [history.undo_depth(), history.redo_depth()],
            "replay": replay,
            "calls": std::mem::take(&mut *calls.lock().unwrap()),
        });
        assert_eq!(result, step["result"], "{} at step {i}", case["name"]);
    }
}

fn replay_cases(guard_in_inverter: bool) {
    for row in include_str!("fixtures/history_configured_effects.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        if case["guard"] == guard_in_inverter {
            replay_case(&case);
        }
    }
}

#[test]
fn join_predicate_reads_length_bound_accepted_changes() {
    replay_cases(false);
}

#[test]
fn inverter_reads_length_bound_accepted_changes() {
    replay_cases(true);
}

#[test]
fn export_does_not_replay_inverters_or_force_deferred_effect_maps() {
    let maps = Arc::new(AtomicUsize::new(0));
    let inverts = Arc::new(AtomicUsize::new(0));
    let effect = StateEffectType::with_mapping({
        let maps = maps.clone();
        move |pos, changes| {
            maps.fetch_add(1, Ordering::Relaxed);
            changes.map_pos(*pos, Assoc::After, MapMode::Simple)
        }
    });
    let state = EditorState::with_extensions(
        "🐙ab",
        inverted_effects({
            let inverts = inverts.clone();
            move |_, tr, _| {
                inverts.fetch_add(1, Ordering::Relaxed);
                tr.effects().to_vec()
            }
        }),
    )
    .unwrap();
    let mut history = History::new(state);
    let counts = || {
        (
            maps.load(Ordering::Relaxed),
            inverts.load(Ordering::Relaxed),
        )
    };
    for (range, text) in [(4..5, "A"), (5..6, "B")] {
        let changes = ChangeSet::single(Change::new(range, text)).unwrap();
        history
            .update(
                Transaction::new(changes).with_effects([effect.of(5)]),
                (),
                |_| (None, ()),
            )
            .unwrap();
    }
    let changes = ChangeSet::single(Change::new(0..4, "")).unwrap();
    history
        .update(
            Transaction::new(changes).with_add_to_history(false),
            (),
            |_| (None, ()),
        )
        .unwrap();
    assert_eq!(counts(), (1, 2));
    history.to_utf16_json().unwrap();
    assert_eq!(counts(), (1, 2));
    assert_eq!(history.undo(), Some(()));
    assert_eq!(counts(), (2, 3));
    history.to_utf16_json().unwrap();
    assert_eq!(counts(), (2, 3));
}
