use codemirror_rs::{
    Assoc,
    utf16::{
        EditorSelection, EditorState, SelectionRange, StateConfig, Text, TextInput,
        search::find_previous,
    },
};
use serde_json::{Value, json};

fn range(range: SelectionRange) -> Value {
    let assoc = match range.assoc() {
        Some(Assoc::Before) => -1,
        Some(Assoc::After) => 1,
        None => 0,
    };
    json!([range.anchor(), range.head(), assoc])
}

#[test]
fn replay_pinned_find_previous_selection_and_scroll_in_unit_coordinates() {
    for line in include_str!("fixtures/search_utf16_find_previous.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let mut lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let pad = serde_json::from_value(row["pad"].clone()).unwrap();
        lines
            .last_mut()
            .unwrap()
            .extend(std::iter::repeat_n(u16::from(b'x'), pad));
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let before: Vec<[usize; 2]> = serde_json::from_value(row["before"].clone()).unwrap();
        let main = serde_json::from_value(row["main"].clone()).unwrap();
        let selection = EditorSelection::new(
            before
                .into_iter()
                .map(|[anchor, head]| SelectionRange::new(anchor, head))
                .collect(),
            main,
        )
        .unwrap();
        let mut state = EditorState::new_with_config(
            TextInput::Text(&doc),
            selection,
            StateConfig::new(&[], true),
        )
        .unwrap();
        let query: Vec<u16> = serde_json::from_value(row["query"].clone()).unwrap();
        let ignore_case = row["ignoreCase"].as_bool().unwrap();

        for (i, expected) in row["results"].as_array().unwrap().iter().enumerate() {
            let context = format!("{name}, step {i}");
            let plan = find_previous(&state, &query, ignore_case).unwrap();
            assert_eq!(plan.is_some(), !expected.is_null(), "{context}");
            let Some(plan) = plan else { continue };
            assert!(plan.transaction.changes.is_empty(), "{context}");
            assert_eq!(plan.transaction.changes.length(), doc.len(), "{context}");
            let scroll = plan.scroll_target().map(range);
            let tx = plan.transaction.apply(&state).unwrap();
            state = tx.state;
            assert_eq!(state.text(), &doc, "{context}");
            let selection = state.selection();
            assert_eq!(
                json!({
                    "selection": selection.ranges().iter().copied().map(range).collect::<Vec<_>>(),
                    "main": selection.main_index(),
                    "scroll": scroll,
                    "event": plan.user_event,
                }),
                *expected,
                "{context}"
            );
        }
    }
}

#[test]
fn empty_query_has_no_find_previous_plan() {
    let doc = Text::from_lines(&[&[0xd835, 0xdc00]]).unwrap();
    let state = EditorState::new(doc, EditorSelection::single(1, 1)).unwrap();
    assert!(find_previous(&state, &[], false).unwrap().is_none());
}
