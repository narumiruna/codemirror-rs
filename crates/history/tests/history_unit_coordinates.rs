//! Regenerate with `node crates/history/tests/fixtures/history_unit_coordinates.mjs <archives>`.

use codemirror_history::utf16::History;
use codemirror_state::{
    Assoc, EditError, MapMode,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, Text},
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
    let [anchor, head]: [usize; 2] = serde_json::from_value(value.clone()).unwrap();
    EditorSelection::single(anchor, head)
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
fn unit_history_matches_the_pinned_edit_replay() {
    for row in include_str!("fixtures/history_unit_coordinates.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let state = EditorState::new(lines(&row["lines"]), selection(&row["initial"])).unwrap();
        let mut history = History::new(state);
        for (index, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let op = &step["op"];
            let replay = match op.as_str() {
                Some("undo") => history.undo().unwrap(),
                Some("redo") => history.redo().unwrap(),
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
                    history
                        .update(
                            &changes,
                            (!target.is_null()).then(|| selection(target)),
                            op["record"].as_bool().unwrap(),
                        )
                        .unwrap();
                    None
                }
            };
            let range = history.state().selection().main();
            let actual = json!({
                "op": op,
                "replay": replay.as_ref().map(geometry),
                "lines": history.state().text().to_lines(),
                "selection": [range.anchor(), range.head(), range.from(), range.to()],
                "depth": [history.undo_depth(), history.redo_depth()],
            });
            assert_eq!(&actual, step, "{name}: step {}", index + 1);
        }
    }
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
