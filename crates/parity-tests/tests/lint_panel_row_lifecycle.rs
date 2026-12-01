//! Replay of Diagnostics panel row interactions from the SHA-512-verified
//! @codemirror/lint 6.9.8, @codemirror/state 6.7.6, and @codemirror/view 6.44.0.
//! Capture with `capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint lint_panel_row_lifecycle.mjs`.

use codemirror_rs::{
    Change, ChangeSet, EditorState, Transaction,
    lint::{
        Diagnostic, LintPanelKeyAction, LintState, Severity, lint_panel_active_mark,
        lint_panel_key_action, open_lint_panel, select_diagnostic, set_diagnostics_for,
    },
    view::keymap::{KeyEvent, KeyModifiers},
};
use serde_json::{Value, json};

fn publish(state: &EditorState, entries: &Value) -> Transaction {
    let diagnostics: Vec<(String, usize, usize)> = serde_json::from_value(entries.clone()).unwrap();
    set_diagnostics_for(
        state,
        diagnostics
            .into_iter()
            .map(|(message, from, to)| Diagnostic::new(from..to, Severity::Warning, message))
            .collect(),
    )
}

#[test]
fn diagnostic_panel_row_lifecycle_matches_pinned_chromium() {
    for line in include_str!("fixtures/lint_panel_row_lifecycle.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let mut state = EditorState::new(case["source"].as_str().unwrap());
        state.update(publish(&state, &case["diagnostics"])).unwrap();
        state.update(open_lint_panel(&state).unwrap()).unwrap();
        for step in case["steps"].as_array().unwrap() {
            let label = format!("{}: {}", case["name"], step["step"]);
            let mut prevented = None;
            let transaction = if let Some(message) = step["click"].as_str() {
                let row = LintState::get(&state)
                    .unwrap()
                    .panel_diagnostics()
                    .into_iter()
                    .find(|row| row.message == message)
                    .unwrap();
                select_diagnostic(&state, &row)
            } else if let Some(key) = step["key"].as_str() {
                let plan =
                    lint_panel_key_action(&state, KeyEvent::new(key, KeyModifiers::default()));
                prevented = Some(plan.is_some());
                match plan {
                    Some(LintPanelKeyAction::Select(transaction)) => Some(transaction),
                    Some(LintPanelKeyAction::Keep) | None => None,
                    other => panic!("unexpected key action {other:?}: {label}"),
                }
            } else if !step["delete"].is_null() {
                let [from, to] = serde_json::from_value(step["delete"].clone()).unwrap();
                Some(Transaction::new(
                    ChangeSet::single(Change::new(from..to, "")).unwrap(),
                ))
            } else if !step["publish"].is_null() {
                Some(publish(&state, &step["publish"]))
            } else {
                None
            };
            let mut transactions = Vec::new();
            if let Some(transaction) = transaction {
                transactions.push(json!({
                    "selection": transaction.selection().is_some(),
                    "scroll": transaction.scroll_into_view(),
                }));
                state.update(transaction).unwrap();
            }
            assert_eq!(json!(transactions), step["transactions"], "{label}");
            assert_eq!(json!(prevented), step["prevented"], "{label}");
            let selection = state.selection().main();
            assert_eq!(
                json!([selection.anchor(), selection.head()]),
                step["selection"],
                "{label}"
            );
            let lint = LintState::get(&state).unwrap();
            assert!(lint.panel_open(), "{label}");
            let selected = lint.selected().map(|row| &row.diagnostic.message);
            assert_eq!(json!(selected), step["selected"], "{label}");
            // Every diagnostic in this trace is a nonempty span. The host can
            // draw the active mark only while the browser has an active option.
            assert_eq!(
                lint_panel_active_mark(&state).is_some(),
                !step["active"].is_null(),
                "{label}"
            );
            let rows: Vec<_> = lint
                .panel_diagnostics()
                .into_iter()
                .map(|row| row.message.clone())
                .collect();
            assert_eq!(json!(rows), step["rows"], "{label}");
        }
    }
}

#[test]
fn a_closed_panel_does_not_restrict_direct_selection() {
    let mut state = EditorState::new("first last");
    let transaction = publish(&state, &json!([["first", 0, 5], ["last", 6, 10]]));
    state.update(transaction).unwrap();
    let rows = LintState::get(&state).unwrap().panel_diagnostics();
    state
        .update(select_diagnostic(&state, &rows[1]).unwrap())
        .unwrap();
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(6..10, "")).unwrap(),
        ))
        .unwrap();
    assert!(LintState::get(&state).unwrap().selected().is_none());
    state
        .update(select_diagnostic(&state, &rows[0]).unwrap())
        .unwrap();
    assert_eq!(state.selection().main().range(), 0..5);
}
