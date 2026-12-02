//! Replay stored snippet lines against pinned CodeMirror 6.20.4.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    autocomplete::{
        Snippet, has_next_snippet_field, has_previous_snippet_field, next_snippet_field,
        previous_snippet_field, snippet_state_extension, start_snippet,
    },
};
use serde_json::{Value, json};

#[test]
fn snippets_keep_inherited_line_content_and_map_linked_fields() {
    let mut failures = Vec::new();
    for line in include_str!("fixtures/snippet_stored_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let separator = row["separator"].as_str();
        let mut extensions = vec![
            snippet_state_extension(),
            ALLOW_MULTIPLE_SELECTIONS.of(true),
        ];
        if let Some(separator) = separator {
            extensions.push(LINE_SEPARATOR.of(separator.into()));
        }
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let template = Snippet::parse(row["template"].as_str().unwrap());
        let mut inputs = vec![Text::from_lines(&lines)];
        if separator == Some("\n") {
            // In this case the raw view and the pinned document start with the same lines.
            inputs.push(Text::new(lines.join("\n")));
        }
        for doc in inputs {
            let input = if doc.has_explicit_lines() {
                "stored"
            } else {
                "raw"
            };
            let mut state = EditorState::create_from_text(
                doc,
                Some(EditorSelection::single(to, to)),
                Extension::group(extensions.clone()),
            )
            .unwrap();
            for expected in row["steps"].as_array().unwrap() {
                let action = expected["action"].as_str().unwrap();
                let tx = match action {
                    "insert" => {
                        let (tx, session) = template.insert(&state, from..to, "  ").unwrap();
                        let inserted: Vec<_> = tx
                            .changes()
                            .text_changes()
                            .map(|(_, insert)| insert.to_lines())
                            .collect();
                        if json!(inserted) != row["insertion"] {
                            failures.push(format!(
                                "{name} ({input}): expected inserted lines {}, got {inserted:?}",
                                row["insertion"]
                            ));
                        }
                        tx.with_effects([start_snippet(session.unwrap())])
                    }
                    "edit" => state.replace_selection("é🦀").unwrap(),
                    "next" => next_snippet_field(&state).unwrap(),
                    "previous" => previous_snippet_field(&state).unwrap(),
                    _ => unreachable!(),
                };
                let scroll = tx.scroll_into_view();
                state.update(tx).unwrap();
                let selection = state.selection();
                let ranges: Vec<_> = selection
                    .ranges()
                    .iter()
                    .map(|range| [range.anchor(), range.head()])
                    .collect();
                let actual = json!({
                    "action": action,
                    "lines": state.text().to_lines(),
                    "slice": state.slice_doc(0..state.text().len()).unwrap(),
                    "selection": ranges,
                    "main": selection.main_index(),
                    "next": has_next_snippet_field(&state),
                    "previous": has_previous_snippet_field(&state),
                    "scroll": scroll,
                });
                if actual != *expected {
                    failures.push(format!(
                        "{name} ({input}): expected {expected}, got {actual}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
