//! Oracle: `fixtures/commands_indent_history.mjs` in pinned headless Chromium.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, ChangeSet, EditorSelection, EditorState, History, SelectionRange,
    Text,
    commands::{IndentUnit, Indentation, indent_selection},
};
use serde_json::{Value, json};

fn number(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn dispatch(changes: Option<&ChangeSet>, event: Option<&str>, scroll: bool) -> Value {
    changes.map_or(Value::Null, |changes| {
        let changes: Vec<_> = changes
            .changes()
            .map(|(range, insert)| json!([range.start, range.end, insert]))
            .collect();
        json!({"changes": changes, "event": event, "scroll": scroll})
    })
}

#[test]
fn indent_selection_replays_equal_byte_replacements() {
    for line in include_str!("fixtures/commands_indent_history.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let selection = EditorSelection::new(
            case["before"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pair| SelectionRange::new(number(&pair[0]), number(&pair[1])))
                .collect(),
            number(&case["main"]),
        )
        .unwrap();
        let state = EditorState::create_from_text(
            Text::new(case["doc"].as_str().unwrap()),
            Some(selection),
            ALLOW_MULTIPLE_SELECTIONS.of(true),
        )
        .unwrap();
        let mut history = History::new(state);
        let mut indent = Indentation::default();
        if case["unit"] == "\t" {
            indent.unit = IndentUnit::Tab;
        }
        let steps = case["steps"].as_array().unwrap();
        for (i, expected) in steps.iter().enumerate() {
            let (handled, actual) = if i == 0 {
                let edit = indent_selection(history.state(), indent, |_, _, _| {
                    Some(number(&case["column"]))
                })
                .unwrap();
                if let Some(edit) = edit {
                    let event = edit.user_event().map(str::to_owned);
                    let (_, report) = history
                        .update_reporting(edit, (), |_| (None, ()), true)
                        .unwrap();
                    (
                        true,
                        dispatch(
                            report.changes.as_ref(),
                            event.as_deref(),
                            report.scroll_into_view,
                        ),
                    )
                } else {
                    (false, Value::Null)
                }
            } else {
                let replay = if i == 1 {
                    history.undo_reporting(true)
                } else {
                    history.redo_reporting(true)
                };
                if let Some(((), report)) = replay {
                    let event = report.replayed_transaction.as_ref().unwrap().user_event();
                    (
                        true,
                        dispatch(report.changes.as_ref(), event, report.scroll_into_view),
                    )
                } else {
                    (false, Value::Null)
                }
            };
            let depth = [history.undo_depth(), history.redo_depth()];
            assert_eq!(
                json!(depth),
                expected["depth"],
                "{name}, step {i}: history depth"
            );
            assert_eq!(actual, expected["dispatch"], "{name}, step {i}: dispatch");
            let state = history.state();
            let ranges: Vec<_> = state
                .selection()
                .ranges()
                .iter()
                .map(|range| [range.anchor(), range.head()])
                .collect();
            assert_eq!(json!(handled), expected["handled"], "{name}, step {i}");
            assert_eq!(state.text().as_str(), expected["text"], "{name}, step {i}");
            assert_eq!(json!(ranges), expected["ranges"], "{name}, step {i}");
            assert_eq!(
                json!(state.selection().main_index()),
                expected["main"],
                "{name}, step {i}"
            );
        }
    }
}
