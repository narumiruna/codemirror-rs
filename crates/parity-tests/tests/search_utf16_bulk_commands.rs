//! Replay the pinned bulk literal commands without UTF-8 conversion.

use codemirror_rs::{
    Assoc, EditError,
    utf16::{
        ChangeSet, EditorSelection, EditorState, SelectionRange, StateConfig, Text, TextInput,
        search::{replace_all_command, select_matches, select_selection_matches},
    },
};
use serde_json::{Value, json};

fn wire(changes: &ChangeSet) -> Vec<Value> {
    changes
        .sections()
        .map(|(size, insert)| match insert {
            None => json!(size),
            Some(insert) => {
                let mut part = vec![json!(size)];
                if !insert.is_empty() {
                    part.extend(insert.to_lines().into_iter().map(|line| json!(line)));
                }
                json!(part)
            }
        })
        .collect()
}

fn range(range: SelectionRange) -> (usize, usize, i8) {
    let assoc = match range.assoc() {
        Some(Assoc::Before) => -1,
        Some(Assoc::After) => 1,
        None => 0,
    };
    (range.anchor(), range.head(), assoc)
}

fn selection(selection: &EditorSelection, repeat: usize, name: &str) -> Value {
    let ranges = selection.ranges();
    let main = selection.main_index();
    if repeat != 0 {
        for (i, r) in ranges.iter().copied().enumerate() {
            assert_eq!(range(r), (i, i + 1, -1), "{name}");
        }
        return json!({"main": main, "consecutive": ranges.len()});
    }
    json!({"main": main, "ranges": ranges.iter().copied().map(range).collect::<Vec<_>>()})
}

#[test]
fn replay_pinned_bulk_commands_in_unit_coordinates() {
    for line in include_str!("fixtures/search_utf16_bulk_commands.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let mut lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let repeat = serde_json::from_value(row["repeat"].clone()).unwrap();
        if repeat != 0 {
            lines = vec![vec![u16::from(b'x'); repeat]];
        }
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let before: Vec<[usize; 2]> = serde_json::from_value(row["before"].clone()).unwrap();
        let main = serde_json::from_value(row["main"].clone()).unwrap();
        let selection_before = EditorSelection::new(
            before
                .into_iter()
                .map(|[anchor, head]| SelectionRange::new(anchor, head))
                .collect(),
            main,
        )
        .unwrap();
        let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let config = StateConfig::new(&separator, row["multi"].as_bool().unwrap());
        let state =
            EditorState::new_with_config(TextInput::Text(&doc), selection_before, config).unwrap();
        let query: Vec<u16> = serde_json::from_value(row["query"].clone()).unwrap();
        let insert: Vec<u16> = serde_json::from_value(row["insert"].clone()).unwrap();
        let ignore_case = row["ignoreCase"].as_bool().unwrap();
        let action = row["action"].as_str().unwrap();
        let command = match action {
            "replaceAll" => replace_all_command(&state, &query, &insert, ignore_case),
            "selectMatches" => select_matches(&state, &query, ignore_case),
            "selectSelectionMatches" => select_selection_matches(&state),
            _ => panic!("unknown command: {action}"),
        };
        if !row["error"].is_null() {
            assert_eq!(row["error"], "InvalidSelection", "{name}");
            assert_eq!(command.unwrap_err(), EditError::InvalidSelection, "{name}");
            continue;
        }
        let command = command.unwrap_or_else(|err| panic!("{name}: {err:?}"));
        let expected = &row["result"];
        assert_eq!(command.is_some(), !expected.is_null(), "{name}");
        let Some(command) = command else { continue };
        assert!(command.scroll_target().is_none(), "{name}");
        assert!(!command.transaction.scroll_into_view, "{name}");
        assert_eq!(command.transaction.changes.length(), doc.len(), "{name}");
        let changes = wire(&command.transaction.changes);
        let selected = command
            .transaction
            .selection
            .as_ref()
            .map(|sel| selection(sel, repeat, name));
        let tx = command.transaction.apply(&state).unwrap();
        let lines = if action == "replaceAll" {
            Some(tx.state.text().to_lines())
        } else {
            assert_eq!(tx.state.text(), &doc, "{name}");
            None
        };
        assert_eq!(
            json!({
                "changes": changes,
                "inverse": wire(&tx.inverse),
                "lines": lines,
                "selected": selected,
                "selection": selection(tx.state.selection(), repeat, name),
                "event": command.user_event,
            }),
            *expected,
            "{name}"
        );
        let undo = tx
            .state
            .update(&tx.inverse, Some(state.selection().clone()))
            .unwrap();
        assert_eq!(undo.state, state, "{name}");
    }
}

#[test]
fn empty_literal_query_does_not_plan_a_bulk_command() {
    let doc = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    let state = EditorState::new(doc, EditorSelection::single(1, 2)).unwrap();
    assert!(
        replace_all_command(&state, &[], &[0xd800], false)
            .unwrap()
            .is_none()
    );
    assert!(select_matches(&state, &[], false).unwrap().is_none());
}
