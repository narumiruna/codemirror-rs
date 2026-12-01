//! Replay of tooltip dismissal in @codemirror/lint 6.9.8, @codemirror/state 6.7.6,
//! and @codemirror/view 6.44.0. Capture with `capture_browser_fixture.mjs`
//! and `fixtures/lint_tooltip_line_end.mjs`.

use std::sync::Arc;

use codemirror_rs::{
    Assoc, EditorState, Extension, LINE_SEPARATOR, Transaction,
    lint::{
        Diagnostic, LintConfig, LintTooltipHide, Severity, active_lint_gutter_tooltip, lint_gutter,
        lint_gutter_tooltip_at, lint_hover_tooltip, lint_tooltip_at, linter,
        open_lint_gutter_tooltip, set_diagnostics,
    },
    view::tooltips::{HoverSession, HoverSide, HoverTarget, Tooltip, active_tooltips},
};
use serde_json::{Value, json};

#[test]
fn lint_tooltips_dismiss_at_the_configured_line_end() {
    for line in include_str!("fixtures/lint_tooltip_line_end.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let hide_on: Option<LintTooltipHide> = if case["keep"] == true {
            Some(Arc::new(|_, _| Some(false)))
        } else {
            None
        };
        let separator = case["separator"]
            .as_str()
            .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into()));
        let mut state = EditorState::with_extensions(
            case["source"].as_str().unwrap(),
            Extension::group([
                linter(
                    None,
                    LintConfig {
                        hide_on,
                        ..Default::default()
                    },
                ),
                separator,
                lint_gutter(Default::default()),
            ]),
        )
        .unwrap();
        let [from, to]: [usize; 2] = serde_json::from_value(case["range"].clone()).unwrap();
        state
            .update(set_diagnostics(vec![Diagnostic::new(
                from..to,
                Severity::Warning,
                "diagnostic",
            )]))
            .unwrap();

        let mut session = HoverSession::default();
        let target = HoverTarget {
            pos: from,
            side: HoverSide::After,
        };
        let request = session.activate_hover(&state, target, Some(lint_hover_tooltip()), None)[0];
        let plan = lint_tooltip_at(&state, from, Assoc::After)
            .unwrap()
            .unwrap();
        let mut tip = Tooltip::new(plan.range.start);
        tip.end = Some(plan.range.end);
        let effect = session.complete(&state, request, vec![tip]).unwrap();
        state
            .update(Transaction::default().with_effects([effect]))
            .unwrap();

        let plan = lint_gutter_tooltip_at(&state, 0).unwrap().unwrap();
        state
            .update(open_lint_gutter_tooltip(&state, 0, plan).unwrap().unwrap())
            .unwrap();
        assert!(!active_tooltips(&state).is_empty(), "{line}");
        assert!(active_lint_gutter_tooltip(&state).is_some(), "{line}");

        let at: usize = serde_json::from_value(case["at"].clone()).unwrap();
        state
            .update(Transaction::new(state.changes([(at..at, "x")]).unwrap()))
            .unwrap();
        assert_eq!(
            json!({
                "body": !active_tooltips(&state).is_empty(),
                "gutter": active_lint_gutter_tooltip(&state).is_some(),
            }),
            case["outcomes"],
            "{line}"
        );
    }
}
