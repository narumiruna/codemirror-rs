//! Lossless transposition captured by `fixtures/utf16_transpose.mjs`.

use codemirror_rs::{
    Assoc, Transaction,
    utf16::{
        ChangeSet, EditorSelection, EditorState, History, StateConfig, Text, TextInput,
        commands::transpose_chars,
    },
};
use serde_json::{Value, json};

fn selection(value: &Value) -> EditorSelection {
    let ranges = value["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|range| {
            let (anchor, head, assoc, bidi, goal, undirectional) =
                serde_json::from_value::<(usize, usize, i8, Option<u8>, Option<f64>, bool)>(
                    range.clone(),
                )
                .unwrap();
            if undirectional {
                EditorSelection::undirectional_range(anchor, head)
            } else {
                let assoc = match assoc {
                    -1 => Some(Assoc::Before),
                    0 => None,
                    1 => Some(Assoc::After),
                    _ => panic!("invalid association"),
                };
                EditorSelection::range(anchor, head, goal, bidi, assoc)
            }
        })
        .collect();
    EditorSelection::new(
        ranges,
        serde_json::from_value(value["main"].clone()).unwrap(),
    )
    .unwrap()
}

fn snapshot(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|range| {
            let assoc = match range.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            json!([
                range.anchor(),
                range.head(),
                assoc,
                range.bidi_level(),
                range.goal_column(),
                range.undirectional(),
            ])
        })
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

fn assert_changes(changes: &ChangeSet, step: &Value, label: &str) {
    let wire = step["changes"].as_str().unwrap();
    assert_eq!(
        *changes,
        ChangeSet::from_json(wire).unwrap(),
        "{label}: changes {} != {wire}",
        changes.to_json(),
    );
}

#[test]
fn unit_transposition_and_history_match_pinned_commands() {
    for row in include_str!("fixtures/utf16_transpose.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let separator: Option<Vec<u16>> = serde_json::from_value(row["separator"].clone()).unwrap();
        let state = EditorState::new_with_config(
            TextInput::Text(&text),
            selection(&row["before"]),
            StateConfig::new(separator.as_deref().unwrap_or_default(), true)
                .with_read_only(row["readOnly"] == true),
        )
        .unwrap();
        assert_eq!(
            snapshot(state.selection()),
            row["before"],
            "{name}: initial selection"
        );
        let steps = row["steps"].as_array().unwrap();
        let plan = transpose_chars(&state).unwrap();
        assert_eq!(plan.is_none(), steps.is_empty(), "{name}: handled");
        let Some(plan) = plan else { continue };
        assert_changes(&plan.changes, &steps[0], name);
        assert_eq!(
            snapshot(plan.selection.as_ref().expect("explicit selection")),
            steps[0]["selection"],
            "{name}: planned selection",
        );

        let mut history = History::new(state);
        for step in steps {
            let event = step["event"].as_str().unwrap();
            let update = match event {
                "move.character" => history.dispatch(&[plan.as_spec()]).unwrap(),
                "undo" => history.undo_transaction().unwrap().unwrap(),
                "redo" => history.redo_transaction().unwrap().unwrap(),
                _ => panic!("unexpected event: {event}"),
            };
            let label = format!("{name}: {event}");
            let tr = update.transaction;
            assert_changes(&update.changes, step, &label);
            assert_eq!(
                json!(tr.state.text().to_lines()),
                step["lines"],
                "{label}: stored lines"
            );
            assert_eq!(
                snapshot(tr.state.selection()),
                step["selection"],
                "{label}: selection"
            );
            assert_eq!(
                json!(tr.annotation(Transaction::user_event_annotation())),
                step["event"],
                "{label}: user event",
            );
            assert_eq!(
                json!(tr.scroll_into_view),
                step["scroll"],
                "{label}: scroll"
            );
            assert_eq!(
                json!([history.undo_depth(), history.redo_depth()]),
                step["depth"],
                "{label}: depth"
            );
        }
    }
}
