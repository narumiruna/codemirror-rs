//! Regenerate with `node crates/history/tests/fixtures/history_unit_coordinates.mjs <archives>`.

use codemirror_history::{
    HistoryIsolation,
    utf16::{History, UpdateMetadata},
};
use codemirror_state::{
    Assoc, EditError, MapMode, SerializationError,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn lines(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn number(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn selection(value: &Value) -> EditorSelection {
    if value.is_object() {
        EditorSelection::from_json(&value.to_string()).unwrap()
    } else {
        let [anchor, head]: [usize; 2] = serde_json::from_value(value.clone()).unwrap();
        EditorSelection::single(anchor, head)
    }
}

fn geometry(changes: &ChangeSet) -> Value {
    let sections: Vec<_> = changes
        .sections()
        .map(|(old, insert)| match insert {
            None => json!(old),
            Some(insert) => {
                let mut section = vec![json!(old)];
                if !insert.is_empty() {
                    section.extend(insert.to_lines().iter().map(|line| json!(line)));
                }
                json!(section)
            }
        })
        .collect();
    let markers: Vec<_> = (0..=changes.length())
        .map(|at| {
            [
                changes.map_pos(at, Assoc::Before, MapMode::Simple),
                changes.map_pos(at, Assoc::After, MapMode::Simple),
                changes.map_pos(at, Assoc::Before, MapMode::TrackDel),
                changes.map_pos(at, Assoc::Before, MapMode::TrackBefore),
                changes.map_pos(at, Assoc::After, MapMode::TrackAfter),
            ]
        })
        .collect();
    json!({"oldLength": changes.length(), "sections": sections, "markers": markers})
}

#[test]
fn unit_history_matches_pinned_replay_and_history_field() {
    check_pinned_history(false, false);
}

#[test]
fn restored_pinned_unit_history_matches_later_replay_and_unrecorded_maps() {
    check_pinned_history(false, true);
}

#[test]
fn unit_grouping_matches_pinned_commands_6_11_2() {
    check_pinned_history(true, false);
}

fn check_pinned_history(timed: bool, restore_every_step: bool) {
    for row in include_str!("fixtures/history_unit_coordinates.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        if timed != row.get("delay").is_some() {
            continue;
        }
        let name = row["name"].as_str().unwrap();
        let delay = row["delay"].as_u64();
        let multiple = row["initial"].is_object();
        let state = EditorState::new_with_config(
            TextInput::Text(&lines(&row["lines"])),
            selection(&row["initial"]),
            StateConfig::new(&[], multiple),
        )
        .unwrap();
        let mut history = History::new(state);
        if let Some(delay) = delay {
            history.set_new_group_delay(delay);
        }
        for (index, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let op = &step["op"];
            let replay = match op.as_str() {
                Some("undo") => history.undo().unwrap(),
                Some("redo") => history.redo().unwrap(),
                Some("undoSelection") => history.undo_selection().unwrap(),
                Some("redoSelection") => history.redo_selection().unwrap(),
                Some("restore") => {
                    history =
                        History::from_json(history.state().clone(), &history.to_json()).unwrap();
                    if let Some(delay) = delay {
                        history.set_new_group_delay(delay);
                    }
                    None
                }
                Some(other) => panic!("unexpected command {other}"),
                None => {
                    let edits = op["edits"].as_array().unwrap().iter().map(|edit| {
                        Change::new(
                            number(&edit["from"])..number(&edit["to"]),
                            lines(&edit["lines"]),
                        )
                    });
                    let changes = ChangeSet::of(history.state().text().len(), edits).unwrap();
                    let target = &op["selection"];
                    let selection = (!target.is_null()).then(|| selection(target));
                    let record = op["record"].as_bool().unwrap();
                    if timed {
                        let isolation = match op["isolation"].as_str() {
                            Some("before") => Some(HistoryIsolation::Before),
                            Some("after") => Some(HistoryIsolation::After),
                            Some("full") => Some(HistoryIsolation::Full),
                            Some(other) => panic!("unexpected isolation {other}"),
                            None => None,
                        };
                        history
                            .update_with_metadata(
                                &changes,
                                selection,
                                record,
                                UpdateMetadata {
                                    time: Some(op["time"].as_u64().unwrap()),
                                    user_event: op["event"].as_str(),
                                    isolation,
                                },
                            )
                            .unwrap();
                    } else {
                        history.update(&changes, selection, record).unwrap();
                    }
                    None
                }
            };
            let range = history.state().selection().main();
            let mut actual = json!({
                "op": op,
                "replay": replay.as_ref().map(geometry),
                "lines": history.state().text().to_lines(),
                "selection": [range.anchor(), range.head(), range.from(), range.to()],
                "depth": [history.undo_depth(), history.redo_depth()],
                "canSelect": [history.can_undo_selection(), history.can_redo_selection()],
                "history": history.to_json(),
            });
            if multiple {
                actual["ranges"] =
                    serde_json::from_str(&history.state().selection().to_json()).unwrap();
            }
            assert_eq!(&actual, step, "{name}: step {}", index + 1);
            if restore_every_step {
                let field = step["history"].as_str().unwrap();
                history =
                    History::from_json(history.state().clone(), field).unwrap_or_else(|error| {
                        panic!("{name}: restore at step {}: {error}", index + 1)
                    });
                assert_eq!(
                    history.to_json(),
                    field,
                    "{name}: restore at step {}",
                    index + 1
                );
            }
        }
    }
}

#[test]
fn an_untimed_recorded_edit_breaks_a_timed_run() {
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let mut history = History::new(state);
    let unit = Text::from_lines(&[&[0xd83d]]).unwrap();
    let append = |len| ChangeSet::of(len, [Change::new(len..len, unit.clone())]).unwrap();
    let timed = UpdateMetadata {
        time: Some(1000),
        ..UpdateMetadata::default()
    };
    history
        .update_with_metadata(&append(0), None, true, timed)
        .unwrap();
    history.update(&append(1), None, true).unwrap();
    history
        .update_with_metadata(
            &append(2),
            None,
            true,
            UpdateMetadata {
                user_event: Some("input.type.compose"),
                ..timed
            },
        )
        .unwrap();
    assert_eq!(history.undo_depth(), 3);
    history
        .update_with_metadata(&append(3), None, true, timed)
        .unwrap();
    assert_eq!(history.undo_depth(), 3);
    history.undo().unwrap().unwrap();
    assert_eq!(history.state().text().to_units(), [0xd83d, 0xd83d]);
}

#[test]
fn invalid_timed_update_does_not_reset_grouping() {
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let mut history = History::new(state.clone());
    let unit = Text::from_lines(&[&[0xde00]]).unwrap();
    let append = |len| ChangeSet::of(len, [Change::new(len..len, unit.clone())]).unwrap();
    let timed = UpdateMetadata {
        time: Some(1000),
        ..UpdateMetadata::default()
    };
    history
        .update_with_metadata(&append(0), None, true, timed)
        .unwrap();
    let field = history.to_json();
    let next = append(1);
    assert_eq!(
        history.update_with_metadata(
            &next,
            Some(EditorSelection::single(3, 3)),
            true,
            UpdateMetadata {
                isolation: Some(HistoryIsolation::Full),
                ..timed
            }
        ),
        Err(EditError::InvalidSelection)
    );
    assert_eq!(history.to_json(), field);
    history
        .update_with_metadata(&next, None, true, timed)
        .unwrap();
    assert_eq!(history.undo_depth(), 1);
    history.undo().unwrap().unwrap();
    assert_eq!(history.state(), &state);
}

#[test]
fn restore_does_not_fill_spans_removed_by_deferred_maps() {
    // The older event refers to a large span no longer present in the document.
    // Split unchanged sections in the changes and map are part of the JSON.
    let field = concat!(
        r#"{"done":[{"changes":[[0,"\ud83d"],1,1,1000000000],"#,
        r#""startSelection":{"ranges":[{"anchor":2,"head":1}],"main":0},"selectionsAfter":[]},"#,
        r#"{"changes":[1,1,[1]],"mapped":[1,-1,1,-1,1000000000,0],"#,
        r#""startSelection":{"ranges":[{"anchor":1,"head":1}],"main":0},"selectionsAfter":[]}],"undone":[]}"#,
    );
    let doc = Text::from_lines(&[&[65, 66, 0xde00]]).unwrap();
    let state = EditorState::new(doc.clone(), EditorSelection::single(1, 1)).unwrap();
    let mut history = History::from_json(state, field).unwrap();
    assert_eq!(history.to_json(), field);
    history.undo().unwrap().unwrap();
    assert_eq!(history.state().text().to_units(), [65, 66]);
    history.undo().unwrap().unwrap();
    assert_eq!(history.state().text().to_units(), [0xd83d, 65, 66]);
    assert_eq!(history.state().selection(), &EditorSelection::single(2, 1));
    history.redo().unwrap().unwrap();
    history.redo().unwrap().unwrap();
    assert_eq!(history.state().text(), &doc);
}

#[test]
fn invalid_unit_history_fields_fail_without_affecting_live_branches() {
    let caret = r#"{"ranges":[{"anchor":0,"head":0}],"main":0}"#;
    let outside = r#"{"ranges":[{"anchor":0,"head":2}],"main":0}"#;
    let overlap = r#"{"ranges":[{"anchor":1,"head":1},{"anchor":0,"head":1}],"main":0}"#;
    let base = format!(r#"{{"selectionsAfter":[{caret}]}}"#);
    let entry = |changes: &str, mapping: &str, start: &str, after: &str| {
        format!(
            r#"{{"changes":{changes},{mapping}"startSelection":{start},"selectionsAfter":{after}}}"#
        )
    };
    let valid = entry(r#"[[1,"\ud83d"]]"#, "", caret, "[]");
    let decode_field =
        |done: &str, undone: &str| format!(r#"{{"done":[{done}],"undone":[{undone}]}}"#);
    let field = decode_field(&valid, &valid);
    let state = EditorState::new(
        Text::from_lines(&[&[0xde00]]).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    let mut history = History::from_json(state, &field).unwrap();
    let invalid = SerializationError::InvalidFormat("UTF-16 history field");
    let length = EditError::MismatchedLength.into();
    let selection = EditError::InvalidSelection.into();
    let wrong_length = entry("[[2]]", "", caret, "[]");
    let mapped = entry(r#"[[1,"a"]]"#, r#""mapped":[2,1],"#, caret, "[]");
    let malformed = [
        (String::from(r#"{"done":[],"undone":[}"#), invalid),
        (String::from(r#"{"done":[],"undone":{}}"#), invalid),
        (decode_field(&valid, &wrong_length), length),
        (decode_field(&format!("{valid},{mapped}"), ""), length),
        (
            decode_field(
                &entry(r#"[[1,"a"]]"#, r#""mapped":[1,0],"#, caret, "[]"),
                "",
            ),
            length,
        ),
        (
            decode_field(&entry("[[1]]", "", outside, "[]"), ""),
            selection,
        ),
        (
            decode_field(&entry("[[1]]", "", caret, &format!("[{outside}]")), ""),
            selection,
        ),
        (
            decode_field(&entry(r#"[[1,"a"]]"#, "", overlap, "[]"), ""),
            invalid,
        ),
        (decode_field(&format!("{valid},{base}"), ""), invalid),
        (
            decode_field(r#"{"changes":[1],"selectionsAfter":[]}"#, ""),
            invalid,
        ),
        (
            decode_field(&entry(r#"[[1,"\uD80Q"]]"#, "", caret, "[]"), ""),
            invalid,
        ),
    ];
    for (json, expected) in malformed {
        assert_eq!(
            History::from_json(history.state().clone(), &json).unwrap_err(),
            expected,
            "{json}"
        );
        assert_eq!(history.to_json(), field);
    }
    history.undo().unwrap().unwrap();
    assert_eq!(history.state().text().to_units(), [0xd83d]);
    assert_eq!((history.undo_depth(), history.redo_depth()), (0, 2));
    history.redo().unwrap().unwrap();
    assert_eq!(history.state().text().to_units(), [0xde00]);
}

#[test]
fn invalid_unit_updates_leave_both_replay_branches_intact() {
    let text = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    let state = EditorState::new(text.clone(), EditorSelection::single(1, 1)).unwrap();
    let mut history = History::new(state);
    let remove_high = ChangeSet::of(2, [Change::new(0..1, Text::default())]).unwrap();
    let remove_low = ChangeSet::of(1, [Change::new(0..1, Text::default())]).unwrap();
    history.update(&remove_high, None, true).unwrap();
    history.update(&remove_low, None, true).unwrap();
    history.undo().unwrap().unwrap();

    let before = history.state().clone();
    assert_eq!(
        history.update(&remove_high, None, false),
        Err(EditError::MismatchedLength)
    );
    assert_eq!(
        history.update(&remove_low, Some(EditorSelection::single(1, 1)), true),
        Err(EditError::InvalidSelection)
    );
    assert_eq!((history.undo_depth(), history.redo_depth()), (1, 1));
    assert_eq!(history.state(), &before);
    assert_eq!(history.redo().unwrap(), Some(remove_low));
    history.undo().unwrap().unwrap();
    history.undo().unwrap().unwrap();
    assert_eq!(history.state().text(), &text);
}

#[test]
fn unit_history_prunes_old_steps() {
    let empty = Text::default();
    let state = EditorState::new(empty, EditorSelection::single(0, 0)).unwrap();
    let mut history = History::new(state);
    let high = Text::from_lines(&[&[0xd83d]]).unwrap();
    for len in 0..121 {
        let edit = ChangeSet::of(len, [Change::new(len..len, high.clone())]).unwrap();
        history.update(&edit, None, true).unwrap();
    }
    assert_eq!(history.undo_depth(), 102);
    for _ in 0..102 {
        assert!(history.undo().unwrap().is_some());
    }
    assert_eq!(history.undo().unwrap(), None);
    assert_eq!(history.state().text().to_units(), vec![0xd83d; 19]);
}

#[test]
fn unit_history_prunes_at_the_pinned_depth_with_a_selection_base() {
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let mut history = History::new(state);
    let empty = ChangeSet::of(0, []).unwrap();
    history
        .update(&empty, Some(EditorSelection::single(0, 0)), true)
        .unwrap();
    assert_eq!(history.undo_depth(), 0);
    assert!(
        history
            .to_json()
            .starts_with(r#"{"done":[{"selectionsAfter":["#)
    );
    let high = Text::from_lines(&[&[0xd83d]]).unwrap();
    for len in 0..120 {
        let edit = ChangeSet::of(len, [Change::new(len..len, high.clone())]).unwrap();
        history.update(&edit, None, true).unwrap();
    }
    assert_eq!(history.undo_depth(), 102);
    assert!(history.to_json().starts_with(r#"{"done":[{"changes":"#));
}
