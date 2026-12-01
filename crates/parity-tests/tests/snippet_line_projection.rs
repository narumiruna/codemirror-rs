//! Snippet insertion and navigation against pinned `@codemirror/autocomplete` 6.20.4.

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Transaction,
    autocomplete::{
        Snippet, active_snippet, has_next_snippet_field, has_previous_snippet_field,
        next_snippet_field, previous_snippet_field, snippet_state_extension, start_snippet,
    },
};
use serde_json::{Value, json};

#[test]
fn multiline_snippets_inherit_logical_line_indent_and_keep_byte_tab_stops() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/snippet_line_projection.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let snippet_state = snippet_state_extension();
        let extensions = match row["separator"].as_str() {
            Some(separator) => {
                Extension::group([snippet_state, LINE_SEPARATOR.of(separator.into())])
            }
            None => snippet_state,
        };
        let mut state =
            EditorState::with_extensions(row["source"].as_str().unwrap(), extensions).unwrap();
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let [anchor, head]: [usize; 2] = serde_json::from_value(row["selection"].clone()).unwrap();
        state
            .update(Transaction::default().with_selection(EditorSelection::single(anchor, head)))
            .unwrap();
        for expected in row["steps"].as_array().unwrap() {
            let action = expected["action"].as_str().unwrap();
            let transaction = match action {
                "insert" => {
                    let template = Snippet::parse(row["template"].as_str().unwrap());
                    let (transaction, session) = template.insert(&state, from..to, "  ").unwrap();
                    transaction.with_effects([start_snippet(session.unwrap())])
                }
                "edit" => state.replace_selection("é😀").unwrap(),
                "next" => next_snippet_field(&state).unwrap(),
                "previous" => previous_snippet_field(&state).unwrap(),
                _ => unreachable!(),
            };
            state.update(transaction).unwrap();
            let main = state.selection().main();
            let actual = json!({
                "action": action,
                "text": state.text().as_str(),
                "selection": [main.anchor(), main.head()],
                "next": has_next_snippet_field(&state),
                "previous": has_previous_snippet_field(&state),
            });
            if actual != *expected {
                mismatches.push(format!("{name}: expected {expected}, got {actual}"));
            }
        }
        assert!(active_snippet(&state).is_none(), "{name}");
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
