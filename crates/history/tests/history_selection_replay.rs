//! Selection replay against SHA-512-pinned commands 6.11.2 and state 6.7.6.
//! Regenerate with `node crates/history/tests/fixtures/history_selection_replay.mjs <archives>`.

use codemirror_history::{History, inverted_effects};
use codemirror_state::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, HISTORY_INFER_SELECTION,
    StateEffectType, Transaction, transaction_filter,
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn selection_replay_keeps_accepted_replacement_geometry() {
    for line in include_str!("fixtures/history_selection_replay.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let source = case["source"].as_str().unwrap();
        let to = byte(&case["to"]);
        let event = case["event"].as_str().map(str::to_owned);
        let mark = StateEffectType::<i64>::new();
        let filter = transaction_filter({
            let changes = ChangeSet::new(
                case["edits"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| Change::new(byte(&c[0])..byte(&c[1]), c[2].as_str().unwrap()))
                    .collect(),
            )
            .unwrap();
            let mark = case["effect"].as_i64().map(|value| mark.of(value));
            move |_, transaction| {
                if event.is_some() && transaction.user_event() == event.as_deref() {
                    Ok(transaction
                        .with_changes(changes.clone())
                        .with_effects(mark.iter().cloned()))
                } else {
                    Ok(transaction)
                }
            }
        });
        let invert = inverted_effects({
            let mark = mark.clone();
            move |_, transaction, _| {
                transaction
                    .effects()
                    .iter()
                    .map(|effect| mark.of(-effect.get(&mark).unwrap()))
                    .collect()
            }
        });
        let state = EditorState::with_extensions(
            source,
            Extension::group([
                EditorState::history_config(None, None),
                HISTORY_INFER_SELECTION.of(()),
                filter,
                invert,
            ]),
        )
        .unwrap();
        let mut history = History::new(state);
        history
            .update(
                Transaction::default()
                    .with_selection(EditorSelection::single(to, to))
                    .with_time(1000)
                    .with_user_event("select.pointer"),
                (),
                |_| (None, ()),
            )
            .unwrap();
        for expected in case["steps"].as_array().unwrap() {
            let command = expected["command"].as_str().unwrap();
            let report = match command {
                "undo" => history.undo_reporting(true),
                "redo" => history.redo_reporting(true),
                "undoSelection" => history.undo_selection_reporting((), true),
                "redoSelection" => history.redo_selection_reporting((), true),
                _ => panic!("unknown replay command: {command}"),
            };
            let accepted = report.map(|(_, report)| {
                let transaction = report.replayed_transaction.unwrap();
                let changes: Vec<_> = report
                    .changes
                    .iter()
                    .flat_map(|set| set.changes())
                    .map(|(range, insert)| json!([range.start, range.end, insert]))
                    .collect();
                assert!(report.selection_set);
                let effects: Vec<_> = report
                    .effects
                    .iter()
                    .map(|effect| *effect.get(&mark).unwrap())
                    .collect();
                json!({"changes": changes, "effects": effects, "event": transaction.user_event(),
                    "scroll": report.scroll_into_view})
            });
            let selection = history.state().selection();
            assert!(selection.main().is_empty());
            let actual = json!({
                "command": command,
                "accepted": accepted,
                "doc": history.state().text().as_str(),
                "head": selection.main().head(),
                "depth": [history.undo_depth(), history.redo_depth()],
                "canSelect": [history.can_undo_selection(), history.can_redo_selection()],
            });
            assert_eq!(&actual, expected, "{}: {command}", case["name"]);
        }
    }
}
