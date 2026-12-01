//! Replay tooltip anchors from pinned `@codemirror/lint` 6.9.8 in Chromium.
//! Recapture with `capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint`
//! and `crates/lint/tests/fixtures/lint_tooltip_cr_separator.mjs`.

use codemirror_lint::{
    Diagnostic, LintConfig, LintGutterConfig, Severity, active_lint_gutter_tooltip, lint_gutter,
    lint_gutter_tooltip_at, lint_hover_tooltip, lint_tooltip_at, linter, open_lint_gutter_tooltip,
    set_diagnostics,
};
use codemirror_state::{Assoc, EditorState, Extension, LINE_SEPARATOR, Transaction};
use codemirror_view::view::tooltips::{HoverSession, HoverSide, HoverTarget, Tooltip};

#[test]
fn tooltip_dismissal_uses_the_configured_cr_line() {
    let mut mismatches = Vec::new();
    for row in include_str!("fixtures/lint_tooltip_cr_separator.tsv").lines() {
        let [label, kind, raw_source, at, before, after]: [&str; 6] =
            row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let source = raw_source.replace("\\r", "\r").replace("\\n", "\n");
        let is_gutter = kind == "gutter";
        let gutter = if is_gutter {
            lint_gutter(LintGutterConfig::default())
        } else {
            Extension::default()
        };
        let mut state = EditorState::with_extensions(
            &source,
            Extension::group([
                LINE_SEPARATOR.of("\r".into()),
                linter(None, LintConfig::default()),
                gutter,
            ]),
        )
        .unwrap();
        let from = source.find("warn").unwrap();
        state
            .update(set_diagnostics(vec![Diagnostic::new(
                from..from + 4,
                Severity::Warning,
                "warning",
            )]))
            .unwrap();
        let hover = lint_hover_tooltip();
        let open = if is_gutter {
            let plan = lint_gutter_tooltip_at(&state, 0).unwrap().unwrap();
            open_lint_gutter_tooltip(&state, 0, plan).unwrap().unwrap()
        } else {
            let pos = from + 1;
            let plan = lint_tooltip_at(&state, pos, Assoc::After).unwrap().unwrap();
            let mut session = HoverSession::default();
            let request = session
                .activate_hover(
                    &state,
                    HoverTarget {
                        pos,
                        side: HoverSide::After,
                    },
                    Some(hover),
                    None,
                )
                .pop()
                .unwrap();
            let mut tip = Tooltip::new(plan.range.start);
            tip.end = Some(plan.range.end);
            tip.above = true;
            let effect = session.complete(&state, request, vec![tip]).unwrap();
            Transaction::default().with_effects([effect])
        };
        let anchor = |state: &EditorState| {
            let positions = if is_gutter {
                active_lint_gutter_tooltip(state).map(|tip| (tip.position, tip.position))
            } else {
                hover
                    .active(state)
                    .unwrap()
                    .tooltips()
                    .first()
                    .map(|tip| (tip.pos, tip.end.unwrap_or(tip.pos)))
            };
            positions.map_or_else(|| "-".to_owned(), |(from, to)| format!("{from}..{to}"))
        };
        state.update(open).unwrap();
        assert_eq!(anchor(&state), before, "opening {label}");
        let at = at.parse().unwrap();
        state
            .update(Transaction::new(state.changes([(at..at, "é")]).unwrap()))
            .unwrap();
        let actual = anchor(&state);
        if actual != after {
            mismatches.push(format!("{label}: got {actual}, expected {after}"));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
