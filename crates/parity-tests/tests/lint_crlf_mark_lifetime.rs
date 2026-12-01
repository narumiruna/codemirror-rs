//! Replay from SHA-512-verified @codemirror/lint 6.9.8, @codemirror/state 6.7.6,
//! and @codemirror/view 6.44.0. Capture with `capture_browser_fixture.mjs`
//! and `fixtures/lint_crlf_mark_lifetime.mjs`.

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, Transaction,
    lint::{
        Diagnostic, LintConfig, LintState, Severity, for_each_diagnostic, lint_hover_tooltip,
        lint_panel_active_mark, lint_tooltip_at, linter, set_diagnostics,
    },
    view::tooltips::{HoverSession, HoverSide, HoverTarget, Tooltip, active_tooltips},
};
use serde_json::{Value, json};

fn snapshot(state: &EditorState) -> Value {
    let mut markers = Vec::new();
    for_each_diagnostic(state, |entry| {
        markers.push([entry.range.start, entry.range.end])
    });
    let active: Vec<_> = lint_panel_active_mark(state)
        .into_iter()
        .map(|mark| [mark.from, mark.to])
        .collect();
    let hover: Vec<_> = active_tooltips(state)
        .into_iter()
        .map(|tip| [tip.tooltip.pos, tip.tooltip.end.unwrap()])
        .collect();
    json!({"markers": markers, "active": active, "hover": hover,
        "panel": LintState::get(state).unwrap().panel_open()})
}

#[test]
fn an_explicit_lf_keeps_cr_in_the_diagnostic_span() {
    for line in include_str!("fixtures/lint_crlf_mark_lifetime.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let source = case["source"].as_str().unwrap();
        let settings = linter(
            None,
            LintConfig {
                auto_panel: true,
                ..Default::default()
            },
        );
        let extensions = match case["separator"].as_str() {
            Some(separator) => Extension::group([settings, LINE_SEPARATOR.of(separator.into())]),
            None => settings,
        };
        let mut state = EditorState::with_extensions(source, extensions).unwrap();
        let [from, to]: [usize; 2] = serde_json::from_value(case["range"].clone()).unwrap();
        state
            .update(set_diagnostics(vec![Diagnostic::new(
                from..to,
                Severity::Warning,
                "break",
            )]))
            .unwrap();
        let hover = lint_hover_tooltip();
        let mut session = HoverSession::default();
        let hit = HoverTarget {
            pos: from,
            side: HoverSide::After,
        };
        let request = session.activate_hover(&state, hit, Some(hover), None)[0];
        let plan = lint_tooltip_at(&state, from, Assoc::After)
            .unwrap()
            .unwrap();
        let mut tip = Tooltip::new(plan.range.start);
        tip.end = Some(plan.range.end);
        let effect = session.complete(&state, request, vec![tip]).unwrap();
        state
            .update(Transaction::default().with_effects([effect]))
            .unwrap();

        let mut snapshots = vec![snapshot(&state)];
        let prefix = "é";
        for change in [
            Change::new(from..from, prefix),
            Change::new(from + prefix.len()..to + prefix.len(), ""),
        ] {
            state
                .update(Transaction::new(ChangeSet::single(change).unwrap()))
                .unwrap();
            snapshots.push(snapshot(&state));
        }
        assert_eq!(state.text().as_str(), "🦀ébad");
        assert_eq!(
            json!(snapshots),
            case["steps"],
            "{source:?}, {}",
            case["separator"]
        );
    }
}
