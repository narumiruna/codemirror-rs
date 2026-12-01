use codemirror_history::History;
use codemirror_state::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, HISTORY_INFER_SELECTION,
    Transaction,
};
use serde_json::{Value, json};

fn snapshot(history: &History<()>) -> Value {
    json!({
        "doc": history.state().text().as_str(),
        "selection": history.state().selection().to_json(),
        "depth": [history.undo_depth(), history.redo_depth()],
        "canSelect": [history.can_undo_selection(), history.can_redo_selection()],
    })
}

#[test]
fn grouped_replacements_keep_their_change_geometry_on_replay() {
    for line in include_str!("fixtures/history_replay_geometry.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let state = EditorState::with_extensions(
            case["doc"].as_str().unwrap(),
            Extension::group([
                EditorState::history_config(None, None),
                HISTORY_INFER_SELECTION.of(()),
            ]),
        )
        .unwrap();
        let mut history = History::new(state);
        for (i, edit) in case["edits"].as_array().unwrap().iter().enumerate() {
            let changes = edit
                .as_array()
                .unwrap()
                .iter()
                .map(|change| {
                    let from = change[0].as_u64().unwrap().try_into().unwrap();
                    let to = change[1].as_u64().unwrap().try_into().unwrap();
                    Change::new(from..to, change[2].as_str().unwrap())
                })
                .collect();
            history
                .update(
                    Transaction::new(ChangeSet::new(changes).unwrap())
                        .with_time(1000 + i as u64)
                        .with_user_event("input.type")
                        .with_selection(EditorSelection::single(1, 1)),
                    (),
                    |_| (None, ()),
                )
                .unwrap();
        }
        assert_eq!(snapshot(&history), case["grouped"], "{}", case["name"]);
        for (i, expected) in case["replay"].as_array().unwrap().iter().enumerate() {
            let length = history.state().text().len();
            let replay = if i % 2 == 0 {
                history.undo_reporting(true)
            } else {
                history.redo_reporting(true)
            };
            let mut actual = snapshot(&history);
            actual["handled"] = json!(replay.is_some());
            actual["changes"] = replay
                .and_then(|(_, report)| report.changes)
                .map_or(Value::Null, |changes| changes.to_json(length).unwrap());
            assert_eq!(&actual, expected, "{} at replay step {i}", case["name"]);
        }
    }
}

#[test]
fn fresh_same_text_replacements_still_do_not_record_history() {
    let configured = EditorState::with_extensions("a", EditorState::history_config(None, None));
    for state in [EditorState::new("a"), configured.unwrap()] {
        let mut history = History::new(state);
        let change = ChangeSet::single(Change::new(0..1, "a")).unwrap();
        let (_, report) = history
            .update_reporting(Transaction::new(change), (), |_| (None, ()), true)
            .unwrap();
        assert!(report.changes.is_none());
        assert_eq!(history.undo_depth(), 0);
    }
}
