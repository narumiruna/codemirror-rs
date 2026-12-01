//! Replay diagnostic navigation from the pinned lint package in Chromium.

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Transaction,
    lint::{
        Diagnostic, Severity, extension, next_diagnostic, previous_diagnostic, set_diagnostics,
    },
};
use serde_json::{Value, json};

fn replay(name: &str) {
    let case = include_str!("fixtures/lint_next_navigation.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|case| case["name"] == name)
        .unwrap();
    let source = case["source"].as_str().unwrap();
    let mut state = EditorState::with_extensions(source, extension()).unwrap();
    let ranges: Vec<[usize; 2]> = serde_json::from_value(case["diagnostics"].clone()).unwrap();
    state
        .update(set_diagnostics(
            ranges
                .into_iter()
                .enumerate()
                .map(|(id, [from, to])| {
                    Diagnostic::new(from..to, Severity::Warning, id.to_string())
                })
                .collect(),
        ))
        .unwrap();

    for step in case["steps"].as_array().unwrap() {
        let (transaction, handled) = if let Some(edit) = step.get("edit") {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(edit.clone()).unwrap();
            let change = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            (Some(Transaction::new(change)), None)
        } else if let Some(caret) = step.get("caret") {
            let caret: usize = serde_json::from_value(caret.clone()).unwrap();
            let selection = EditorSelection::single(caret, caret);
            (Some(Transaction::default().with_selection(selection)), None)
        } else {
            let transaction = if step["previous"] == true {
                previous_diagnostic(&state)
            } else {
                next_diagnostic(&state)
            };
            let handled = transaction.is_some();
            (transaction, Some(handled))
        };
        let mut scrolls = Vec::new();
        if let Some(transaction) = transaction {
            if transaction.selection().is_some() {
                scrolls.push(transaction.scroll_into_view());
            }
            state.update(transaction).unwrap();
        }
        let selection = state.selection().main();
        let context = step["step"].as_str().unwrap();
        assert_eq!(
            json!([selection.anchor(), selection.head()]),
            step["selection"],
            "{context}"
        );
        assert_eq!(json!(handled), step["handled"], "{context}");
        assert_eq!(json!(scrolls), step["scrolls"], "{context}");
    }
}

#[test]
fn last_matching_marker_sets_the_head() {
    replay("last matching marker");
}

#[test]
fn navigation_uses_retained_marker_layers_after_edits() {
    replay("retained marker layer");
}

#[test]
fn navigation_preserves_a_reversed_selection() {
    replay("reversed selection");
}

#[test]
fn previous_diagnostic_preserves_layer_order_when_starts_tie() {
    replay("previous uses retained layers for a tied start");
}

#[test]
fn wrap_to_the_current_regular_selection_is_not_handled() {
    replay("single regular marker");
}
