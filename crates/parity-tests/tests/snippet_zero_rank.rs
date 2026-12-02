//! Replay the zero tab-stop rank from pinned CodeMirror. See `fixtures/snippet_zero_rank.md`.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorState, Extension, Transaction,
    autocomplete::{
        Snippet, has_next_snippet_field, has_previous_snippet_field, next_snippet_field,
        previous_snippet_field, snippet_state_extension, start_snippet,
    },
};
use serde_json::{Value, json};

fn replay(name: &str) {
    let row = include_str!("fixtures/snippet_zero_rank.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == name)
        .unwrap();
    let template = Snippet::parse(row["template"].as_str().unwrap());
    let mut state = EditorState::with_extensions(
        "",
        Extension::group([
            snippet_state_extension(),
            ALLOW_MULTIPLE_SELECTIONS.of(true),
        ]),
    )
    .unwrap();
    for (index, expected) in row["steps"].as_array().unwrap().iter().enumerate() {
        let action = expected["action"].as_str().unwrap();
        let transaction = match action {
            "insert" => {
                let (insert, session) = template.insert(&state, 0..0, "  ").unwrap();
                Some(insert.with_effects([start_snippet(session.unwrap())]))
            }
            "next" => next_snippet_field(&state),
            "previous" => previous_snippet_field(&state),
            _ => panic!("unexpected action {action}"),
        };
        let handled = transaction.is_some();
        let scroll = transaction
            .as_ref()
            .is_some_and(Transaction::scroll_into_view);
        if let Some(transaction) = transaction {
            state.update(transaction).unwrap();
        }
        let selection = state.selection();
        let ranges: Vec<_> = selection
            .ranges()
            .iter()
            .map(|range| [range.anchor(), range.head()])
            .collect();
        assert_eq!(
            json!({"action": action, "handled": handled, "doc": state.text().as_str(),
                "ranges": ranges, "main": selection.main_index(), "next": has_next_snippet_field(&state),
                "previous": has_previous_snippet_field(&state), "scroll": scroll}),
            *expected,
            "{name}: step {index} ({action})",
        );
    }
}

#[test]
fn zero_precedes_named_and_anonymous_fields() {
    replay("zero before named and anonymous fields");
}

#[test]
fn zero_links_with_numbered_field_one_billion() {
    replay("one billion aliases zero");
}

#[test]
fn zero_is_final_after_ordinary_numbered_fields() {
    replay("zero is final after ordinary numeric fields");
}
