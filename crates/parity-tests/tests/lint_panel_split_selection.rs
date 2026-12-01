//! Replay of split diagnostic selection against the SHA-512-verified archives
//! for @codemirror/lint 6.9.8, @codemirror/state 6.7.6, and @codemirror/view 6.44.0.
//! Recapture from the repository root (the oracle reports UTF-8 byte positions):
//! `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/parity-tests/tests/fixtures/lint_panel_split_selection.mjs`

use codemirror_rs::{
    Change, ChangeSet, EditorState, Transaction,
    lint::{
        Diagnostic, LintConfig, LintPanelKeyAction, LintState, Severity, lint_panel_active_mark,
        lint_panel_key_action, linter, open_lint_panel, select_diagnostic, set_diagnostics_for,
    },
    view::keymap::{KeyEvent, KeyModifiers},
};
use serde_json::{Value, json};

fn open(source: &str, diagnostics: Vec<Diagnostic>) -> EditorState {
    let mut state =
        EditorState::with_extensions(source, linter(None, LintConfig::default())).unwrap();
    state
        .update(set_diagnostics_for(&state, diagnostics))
        .unwrap();
    state.update(open_lint_panel(&state).unwrap()).unwrap();
    state
}

fn select(state: &mut EditorState, row: &str) {
    let diagnostic = LintState::get(state)
        .unwrap()
        .panel_diagnostics()
        .into_iter()
        .find(|d| d.message == row)
        .unwrap();
    let transaction = select_diagnostic(state, &diagnostic).unwrap();
    assert!(transaction.scroll_into_view());
    state.update(transaction).unwrap();
}

fn edit(state: &mut EditorState, from: usize, to: usize, insert: &str) {
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(from..to, insert)).unwrap(),
        ))
        .unwrap();
}

#[test]
fn split_panel_selection_matches_the_pinned_browser() {
    for line in include_str!("fixtures/lint_panel_split_selection.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let diagnostics: Vec<(String, usize, usize)> =
            serde_json::from_value(case["diagnostics"].clone()).unwrap();
        let mut state = open(
            case["source"].as_str().unwrap(),
            diagnostics
                .into_iter()
                .map(|(message, from, to)| Diagnostic::new(from..to, Severity::Warning, message))
                .collect(),
        );
        for step in case["steps"].as_array().unwrap() {
            let label = format!("{}: {}", case["name"], step["step"]);
            if let Some(row) = step["row"].as_str() {
                select(&mut state, row);
            } else if let Some(key) = step["key"].as_str() {
                let event = KeyEvent::new(key, KeyModifiers::default());
                let Some(LintPanelKeyAction::Select(transaction)) =
                    lint_panel_key_action(&state, event)
                else {
                    panic!("expected movement: {label}");
                };
                assert!(transaction.scroll_into_view());
                state.update(transaction).unwrap();
            } else if !step["edit"].is_null() {
                let (from, to, insert): (usize, usize, String) =
                    serde_json::from_value(step["edit"].clone()).unwrap();
                edit(&mut state, from, to, &insert);
            }
            let selection = state.selection().main();
            assert_eq!(
                json!([selection.anchor(), selection.head()]),
                step["selection"],
                "{label}"
            );
            let lint = LintState::get(&state).unwrap();
            assert_eq!(
                json!(lint.selected().map(|d| &d.diagnostic.message)),
                step["selected"],
                "{label}"
            );
            let rows: Vec<_> = lint
                .panel_diagnostics()
                .into_iter()
                .map(|d| d.message.clone())
                .collect();
            assert_eq!(json!(rows), step["rows"], "{label}");
            let marks: Vec<_> = lint_panel_active_mark(&state)
                .into_iter()
                .map(|mark| [mark.from, mark.to])
                .collect();
            assert_eq!(json!(marks), step["active"], "{label}");
        }
    }
}

#[test]
fn reversed_marker_bounds_collapse_to_the_first_marker_without_an_active_mark() {
    let mut state = open(
        "abcdefghij",
        vec![
            Diagnostic::new(0..6, Severity::Warning, "base"),
            Diagnostic::new(2..5, Severity::Warning, "target"),
            Diagnostic::new(2..2, Severity::Info, "point"),
        ],
    );
    edit(&mut state, 2, 2, "🦀");
    // The target's span now starts at byte 6, but the last stored marker
    // is still a point at byte 2. The pin cannot draw that reversed mark.
    select(&mut state, "target");
    assert_eq!(state.selection().main().range(), 6..6);
    let lint = LintState::get(&state).unwrap();
    let selected = lint.selected().unwrap();
    assert_eq!(selected.diagnostic.message, "target");
    assert_eq!(selected.range, 6..6);
    assert!(lint_panel_active_mark(&state).is_none());
}
