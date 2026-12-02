//! Replay against SHA-512-pinned Commands 6.11.2 and State 6.7.6.
//! Regenerate with `node crates/history/tests/fixtures/history_unit_config.mjs <archives>`.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use codemirror_history::{
    HistoryIsolation,
    utf16::{History, UpdateMetadata},
};
use codemirror_state::{
    Assoc, EditError, MapMode,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, Text},
};
use serde_json::{Value, json, value::RawValue};

type Calls = Arc<Mutex<Vec<Value>>>;

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn configure(history: &mut History, config: &Value, calls: &Calls) {
    if let Some(depth) = config["minDepth"].as_u64() {
        history.set_min_depth(depth.try_into().unwrap());
    }
    if let Some(delay) = config["newGroupDelay"].as_u64() {
        history.set_new_group_delay(delay);
    }
    if config["customJoin"] == true {
        let calls = calls.clone();
        history.set_join_to_event(move |changes, metadata, adjacent| {
            let length = changes.length();
            assert_eq!(
                changes.map_pos(length + 1, Assoc::After, MapMode::Simple),
                None
            );
            let groups = changes
                .desc()
                .changed_range_groups()
                .map(|(old, new)| [[old.start, old.end], [new.start, new.end]])
                .collect::<Vec<_>>();
            let isolation = metadata.isolation.map(|side| match side {
                HistoryIsolation::Before => "before",
                HistoryIsolation::After => "after",
                HistoryIsolation::Full => "full",
            });
            calls.lock().unwrap().push(json!({
                "event": metadata.user_event, "time": metadata.time, "isolation": isolation,
                "adjacent": adjacent, "length": length,
                "end": changes.map_pos(length, Assoc::After, MapMode::Simple),
                "groups": groups, "changes": changes.to_json(),
            }));
            match metadata.user_event {
                Some("input.type.allow") => true,
                Some("input.type.veto" | "input.type.compose") => false,
                _ => adjacent,
            }
        });
    }
}

fn replay_case(case: &Value) {
    let state = EditorState::new(text(&case["doc"]), EditorSelection::single(1, 1)).unwrap();
    let mut history = History::new(state);
    let calls = Calls::default();
    configure(&mut history, &case["config"], &calls);
    for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
        let op = &step["op"];
        let replay = if let Some(config) = op.get("restore") {
            let field = history.to_json();
            history = History::from_json(history.state().clone(), &field).unwrap();
            assert_eq!(history.to_json(), field);
            configure(&mut history, config, &calls);
            None
        } else if let Some(command) = op.as_str() {
            match command {
                "undo" => history.undo(),
                "redo" => history.redo(),
                "undoSelection" => history.undo_selection(),
                "redoSelection" => history.redo_selection(),
                _ => panic!("unknown command {command}"),
            }
            .unwrap()
        } else {
            let edits = op["changes"].as_array().into_iter().flatten().map(|edit| {
                let pos = |key| serde_json::from_value::<usize>(edit[key].clone()).unwrap();
                Change::new(pos("from")..pos("to"), text(&edit["lines"]))
            });
            let changes = ChangeSet::of(history.state().text().len(), edits).unwrap();
            let selection = op.get("selection").map(|value| {
                let [anchor, head] = serde_json::from_value(value.clone()).unwrap();
                EditorSelection::single(anchor, head)
            });
            let isolation = op["isolation"].as_str().map(|side| match side {
                "before" => HistoryIsolation::Before,
                "after" => HistoryIsolation::After,
                "full" => HistoryIsolation::Full,
                _ => panic!("unknown isolation side {side}"),
            });
            history
                .update_with_metadata(
                    &changes,
                    selection,
                    op["record"].as_bool().unwrap_or(true),
                    UpdateMetadata {
                        user_event: op["event"].as_str(),
                        time: op["time"].as_u64(),
                        isolation,
                    },
                )
                .unwrap();
            None
        };
        let field = history.to_json();
        let branches: BTreeMap<String, Vec<&RawValue>> = serde_json::from_str(&field).unwrap();
        let mut actual = json!({
            "op": op,
            "replay": replay.as_ref().map(ChangeSet::to_json),
            "calls": std::mem::take(&mut *calls.lock().unwrap()),
            "doc": history.state().text().to_lines(),
            "selection": serde_json::from_str::<Value>(&history.state().selection().to_json()).unwrap(),
            "depth": [history.undo_depth(), history.redo_depth()],
            "canSelect": [history.can_undo_selection(), history.can_redo_selection()],
            "branches": [branches["done"].len(), branches["undone"].len()],
        });
        if step.get("history").is_some() {
            actual["history"] = json!(field);
        }
        assert_eq!(&actual, step, "{}: step {}", case["name"], i + 1);
    }
}

#[test]
fn configured_unit_history_matches_pinned_commands() {
    for row in include_str!("fixtures/history_unit_config.jsonl").lines() {
        replay_case(&serde_json::from_str(row).unwrap());
    }
}

#[test]
fn invalid_and_untimed_updates_skip_the_configured_join_predicate() {
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let mut history = History::new(state);
    let calls = Arc::new(AtomicUsize::new(0));
    history.set_join_to_event({
        let calls = calls.clone();
        move |_, _, adjacent| {
            calls.fetch_add(1, Ordering::Relaxed);
            adjacent
        }
    });
    let append = |len| {
        let insert = Text::from_lines(&[&[0xd83d]]).unwrap();
        ChangeSet::of(len, [Change::new(len..len, insert)]).unwrap()
    };
    let timed = UpdateMetadata {
        time: Some(1000),
        ..UpdateMetadata::default()
    };
    history
        .update_with_metadata(&append(0), None, true, timed)
        .unwrap();
    let field = history.to_json();
    assert_eq!(
        history.update_with_metadata(
            &append(1),
            Some(EditorSelection::single(3, 3)),
            true,
            UpdateMetadata {
                isolation: Some(HistoryIsolation::Full),
                ..timed
            },
        ),
        Err(EditError::InvalidSelection)
    );
    assert_eq!(history.to_json(), field);
    assert_eq!(calls.load(Ordering::Relaxed), 0);

    history
        .update_with_metadata(&append(1), None, true, timed)
        .unwrap();
    assert_eq!(history.undo_depth(), 1);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    history.update(&append(2), None, true).unwrap();
    history
        .update_with_metadata(
            &append(3),
            None,
            true,
            UpdateMetadata {
                user_event: Some("input.type.compose"),
                ..timed
            },
        )
        .unwrap();
    assert_eq!(history.undo_depth(), 3);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}
