//! Replay key dispatch in the pinned Diagnostics panel from `fixtures/lint_panel_keycodes.mjs`.

use std::sync::{Arc, Mutex};

use codemirror_lint::{
    Action, Diagnostic, LintPanelKeyAction, LintState, Severity, lint_panel_legacy_key_action,
    open_lint_panel, run_action, set_diagnostics_for,
};
use codemirror_state::{EditorState, Transaction};
use codemirror_view::view::keymap::KeyModifiers;

#[test]
fn panel_uses_only_its_raw_legacy_key_codes() {
    let mut mismatches = Vec::new();
    for row in include_str!("fixtures/lint_panel_keycodes.tsv").lines() {
        let [label, _reported_name, code, modifier, expected]: [&str; 5] =
            row.splitn(5, '\t').collect::<Vec<_>>().try_into().unwrap();
        let calls = Arc::new(Mutex::new(None));
        let mut first = Diagnostic::new(3..5, Severity::Warning, "first");
        first.actions.push(Action::new("Fix", {
            let calls = calls.clone();
            move |_, range| {
                *calls.lock().unwrap() = Some(format!("{}..{}", range.start, range.end));
                Ok(Transaction::default())
            }
        }));
        let second = Diagnostic::new(6..8, Severity::Warning, "second");
        let mut state = EditorState::new("é aa bb");
        state
            .update(set_diagnostics_for(&state, vec![first, second]))
            .unwrap();
        state.update(open_lint_panel(&state).unwrap()).unwrap();

        let action = lint_panel_legacy_key_action(
            &state,
            code.parse().unwrap(),
            KeyModifiers {
                shift: modifier == "shift",
                control: modifier == "control",
                ..Default::default()
            },
        );
        let actual_handled = if action.is_some() { "1" } else { "0" };
        let mut actual_focus = "panel";
        match action {
            Some(LintPanelKeyAction::Select(transaction)) => state.update(transaction).unwrap(),
            Some(LintPanelKeyAction::FocusEditor) => actual_focus = "editor",
            Some(LintPanelKeyAction::CloseAndFocusEditor(transaction)) => {
                state.update(transaction).unwrap();
                actual_focus = "editor";
            }
            Some(LintPanelKeyAction::RunAction { diagnostic, index }) => state
                .update(run_action(&state, &diagnostic, index).unwrap().unwrap())
                .unwrap(),
            Some(LintPanelKeyAction::Keep) | None => {}
        }
        let lint = LintState::get(&state).unwrap();
        let actual_selected = lint
            .selected()
            .filter(|_| lint.panel_open())
            .map_or("-", |row| row.diagnostic.message.as_str());
        let recorded = calls.lock().unwrap();
        let actual = [
            actual_handled,
            actual_focus,
            actual_selected,
            recorded.as_deref().unwrap_or("-"),
        ];
        let expected = expected.split('\t').collect::<Vec<_>>();
        if expected != actual {
            mismatches.push(format!("{label}: {actual:?} != {expected:?}"));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
