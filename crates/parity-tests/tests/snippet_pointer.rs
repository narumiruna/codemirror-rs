//! State transitions from the pinned @codemirror/autocomplete 6.20.4 pointer handler.
//! Recapture from the repository root with:
//! `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/autocomplete crates/parity-tests/tests/fixtures/snippet_pointer.mjs`
//! The fixture supplies hit-test results and records positions as UTF-8 byte offsets.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Change, ChangeSet, EditorState, Extension, Transaction,
    autocomplete::{
        Snippet, has_next_snippet_field, has_previous_snippet_field, next_snippet_field,
        select_snippet_field_at, snippet_state_extension, start_snippet,
    },
};
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn snippet_pointer_handler_matches_pinned_state_transitions() {
    for line in include_str!("fixtures/snippet_pointer.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let template = Snippet::parse(row["template"].as_str().unwrap());
        let mut state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            Extension::group([
                snippet_state_extension(),
                ALLOW_MULTIPLE_SELECTIONS.of(true),
            ]),
        )
        .unwrap();
        for step in row["steps"].as_array().unwrap() {
            let action = &step["action"];
            let transaction = if action["insert"] == true {
                let pos = state.text().len();
                let (insert, session) = template.insert(&state, pos..pos, "  ").unwrap();
                Some(insert.with_effects([start_snippet(session.unwrap())]))
            } else if action["next"] == true {
                next_snippet_field(&state)
            } else if let Some(edit) = action["edit"].as_array() {
                let change = Change::new(
                    offset(&edit[0])..offset(&edit[1]),
                    edit[2].as_str().unwrap(),
                );
                Some(Transaction::new(ChangeSet::single(change).unwrap()))
            } else {
                let click = action.get("click").unwrap();
                (!click.is_null())
                    .then(|| offset(click))
                    .and_then(|pos| select_snippet_field_at(&state, pos))
            };
            let handled = transaction.is_some();
            let scroll = transaction
                .as_ref()
                .is_some_and(Transaction::scroll_into_view);
            if let Some(transaction) = transaction {
                state.update(transaction).unwrap();
            }
            let selection: Vec<_> = state
                .selection()
                .ranges()
                .iter()
                .map(|range| [range.anchor(), range.head()])
                .collect();
            assert_eq!(
                json!({"action": action, "handled": handled, "doc": state.text().as_str(),
                    "selection": selection, "hasNext": has_next_snippet_field(&state),
                    "hasPrev": has_previous_snippet_field(&state), "scroll": scroll}),
                *step,
                "{}: {action}",
                row["name"],
            );
        }
    }
}

#[test]
fn snippet_pointer_rejects_offsets_inside_a_scalar_or_after_the_document() {
    let mut state = EditorState::with_extensions("", snippet_state_extension()).unwrap();
    let (insert, session) = Snippet::parse("${1:x} ${2:🙂} ${0}")
        .insert(&state, 0..0, "  ")
        .unwrap();
    state
        .update(insert.with_effects([start_snippet(session.unwrap())]))
        .unwrap();
    assert!(select_snippet_field_at(&state, 3).is_none());
    assert!(select_snippet_field_at(&state, state.text().len() + 1).is_none());
    let valid = select_snippet_field_at(&state, 2).unwrap();
    assert!(valid.add_to_history());
}
