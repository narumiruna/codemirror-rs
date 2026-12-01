//! Replay of the active panel mark from the SHA-512-verified npm archives for
//! @codemirror/lint 6.9.8, @codemirror/state 6.7.6, and @codemirror/view 6.44.0.
//! From the repository root, recapture with:
//! `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/parity-tests/tests/fixtures/lint_panel_active_mark.mjs`
//! The capture converts UTF-16 positions to UTF-8 bytes.

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, RangeValue, Transaction,
    lint::{
        Diagnostic, LintConfig, LintState, Severity, close_lint_panel, lint_panel_active_mark,
        linter, open_lint_panel, select_diagnostic, set_diagnostics_for,
    },
};
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn panel_selection_marks_match_the_pinned_view() {
    let capture: Value =
        serde_json::from_str(include_str!("fixtures/lint_panel_active_mark.jsonl")).unwrap();
    let mut editor = EditorState::with_extensions(
        capture["source"].as_str().unwrap(),
        linter(None, LintConfig::default()),
    )
    .unwrap();
    for step in capture["steps"].as_array().unwrap() {
        let transaction = if let Some(rows) = step["publish"].as_array() {
            let diagnostics = rows
                .iter()
                .map(|row| {
                    Diagnostic::new(
                        offset(&row[1])..offset(&row[2]),
                        Severity::Warning,
                        row[0].as_str().unwrap(),
                    )
                })
                .collect();
            set_diagnostics_for(&editor, diagnostics)
        } else if let Some(open) = step["open"].as_bool() {
            if open {
                open_lint_panel(&editor).unwrap()
            } else {
                close_lint_panel(&editor).unwrap()
            }
        } else if let Some(cursor) = step.get("cursor").map(offset) {
            Transaction::default().with_selection(EditorSelection::single(cursor, cursor))
        } else if let Some(row) = step["row"].as_str() {
            let diagnostic = LintState::get(&editor)
                .unwrap()
                .panel_diagnostics()
                .into_iter()
                .find(|diagnostic| diagnostic.message == row)
                .unwrap();
            select_diagnostic(&editor, &diagnostic).unwrap()
        } else if let Some(edit) = step["edit"].as_array() {
            let change = Change::new(
                offset(&edit[0])..offset(&edit[1]),
                edit[2].as_str().unwrap(),
            );
            Transaction::new(ChangeSet::single(change).unwrap())
        } else {
            assert_eq!(step["disable"], true);
            Transaction::default().with_effects([Extension::default().reconfigure()])
        };
        editor.update(transaction).unwrap();

        let panel = LintState::get(&editor).filter(|lint| lint.panel_open());
        assert_eq!(json!(panel.is_some()), step["panel"], "{step}");
        let selected = panel
            .as_ref()
            .and_then(|lint| lint.selected())
            .map(|selected| selected.diagnostic.message.as_str());
        assert_eq!(json!(selected), step["selected"], "{step}");
        let marks: Vec<_> = lint_panel_active_mark(&editor)
            .into_iter()
            .map(|mark| {
                json!([
                    mark.from,
                    mark.to,
                    mark.value.class(),
                    mark.value.start_side() < 0,
                    mark.value.end_side() > 0,
                ])
            })
            .collect();
        assert_eq!(json!(marks), step["marks"], "{step}");
    }
}
