//! Selection-only history of snippet navigation in pinned CodeMirror.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorState, Extension, History, Transaction,
    autocomplete::{
        Snippet, has_next_snippet_field, has_previous_snippet_field, next_snippet_field,
        previous_snippet_field, select_snippet_field_at, snippet_state_extension, start_snippet,
    },
};
use serde_json::{Value, json};

fn apply(history: &mut History<()>, transaction: Option<Transaction>) -> bool {
    if let Some(transaction) = transaction {
        history.update(transaction, (), |_| (None, ())).unwrap();
        true
    } else {
        false
    }
}

#[test]
fn snippet_moves_are_undoable_without_reverting_the_insertion() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/snippet_selection_history.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            Extension::group([
                snippet_state_extension(),
                ALLOW_MULTIPLE_SELECTIONS.of(true),
            ]),
        )
        .unwrap();
        let mut history = History::new(state);
        for expected in row["steps"].as_array().unwrap() {
            let action = expected["action"].as_str().unwrap();
            let state = history.state();
            let handled = match action {
                "insert" => {
                    let pos = state.text().len();
                    let snippet = Snippet::parse(row["template"].as_str().unwrap());
                    let (transaction, session) = snippet.insert(state, pos..pos, "  ").unwrap();
                    apply(
                        &mut history,
                        Some(transaction.with_effects([start_snippet(session.unwrap())])),
                    )
                }
                "next" => {
                    let transaction = next_snippet_field(state);
                    apply(&mut history, transaction)
                }
                "previous" => {
                    let transaction = previous_snippet_field(state);
                    apply(&mut history, transaction)
                }
                "click" => {
                    let pos = state.text().as_str().find('文').unwrap();
                    let transaction = select_snippet_field_at(state, pos);
                    apply(&mut history, transaction)
                }
                "undoSelection" => history.undo_selection(()).is_some(),
                "redoSelection" => history.redo_selection(()).is_some(),
                "undo" => history.undo().is_some(),
                "redo" => history.redo().is_some(),
                _ => unreachable!(),
            };
            let state = history.state();
            let selection: Vec<_> = state
                .selection()
                .ranges()
                .iter()
                .map(|range| [range.anchor(), range.head()])
                .collect();
            let actual = json!({
                "action": action, "handled": handled, "doc": state.text().as_str(),
                "selection": selection, "next": has_next_snippet_field(state),
                "previous": has_previous_snippet_field(state),
                "canUndoSelection": history.can_undo_selection(),
                "canRedoSelection": history.can_redo_selection(),
                "undoDepth": history.undo_depth(), "redoDepth": history.redo_depth(),
            });
            if actual != *expected {
                mismatches.push(format!(
                    "{name} {action}: expected {expected}, got {actual}"
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
