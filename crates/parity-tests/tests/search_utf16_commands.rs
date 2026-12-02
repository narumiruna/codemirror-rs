use codemirror_rs::{
    Assoc,
    utf16::{
        ChangeSet, EditorSelection, EditorState, SelectionRange, StateConfig, Text, TextInput,
        search::{find_next, replace_next},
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

fn range(range: SelectionRange) -> Value {
    let assoc = match range.assoc() {
        Some(Assoc::Before) => -1,
        Some(Assoc::After) => 1,
        None => 0,
    };
    json!([range.anchor(), range.head(), assoc])
}

fn selection(selection: &EditorSelection) -> Value {
    json!({
        "main": selection.main_index(),
        "ranges": selection.ranges().iter().copied().map(range).collect::<Vec<_>>(),
    })
}

#[test]
fn replay_pinned_literal_commands_in_unit_coordinates() {
    for line in include_str!("fixtures/search_utf16_commands.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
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
        let config = StateConfig::new(&separator, true);
        let mut state =
            EditorState::new_with_config(TextInput::Text(&doc), selection_before, config).unwrap();
        let query: Vec<u16> = serde_json::from_value(row["query"].clone()).unwrap();
        let insert: Vec<u16> = serde_json::from_value(row["insert"].clone()).unwrap();
        let ignore_case = row["ignoreCase"].as_bool().unwrap();

        for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let action = step["action"].as_str().unwrap();
            let result = &step["result"];
            let context = format!("{name}, step {i} ({action})");
            let command = match action {
                "findNext" => find_next(&state, &query, ignore_case),
                "replaceNext" => replace_next(&state, &query, &insert, ignore_case),
                _ => panic!("unknown command: {action}"),
            }
            .unwrap_or_else(|err| panic!("{context}: {err:?}"));
            assert_eq!(command.is_some(), !result.is_null(), "{context}");
            let Some(command) = command else { continue };
            let scroll = command.scroll_target().map(range);
            assert_eq!(
                command.transaction.scroll_into_view,
                scroll.is_some(),
                "{context}"
            );
            assert_eq!(
                command.transaction.changes.length(),
                state.text().len(),
                "{context}"
            );
            let changes = wire(&command.transaction.changes);
            let selected = command.transaction.selection.as_ref().map(selection);
            let tx = command.transaction.apply(&state).unwrap();
            assert_eq!(
                json!({
                    "changes": changes,
                    "inverse": wire(&tx.inverse),
                    "lines": tx.state.text().to_lines(),
                    "selected": selected,
                    "selection": selection(tx.state.selection()),
                    "scroll": scroll,
                    "event": command.user_event,
                }),
                *result,
                "{context}"
            );
            let undo = tx
                .state
                .update(&tx.inverse, Some(state.selection().clone()))
                .unwrap();
            assert_eq!(undo.state, state, "{context}");
            state = tx.state;
        }
    }
}

#[test]
fn empty_query_does_not_request_a_panel_or_dispatch() {
    let doc = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    let state = EditorState::new(doc, EditorSelection::single(1, 1)).unwrap();
    assert!(find_next(&state, &[], false).unwrap().is_none());
    assert!(
        replace_next(&state, &[], &[0xd800], false)
            .unwrap()
            .is_none()
    );
}
