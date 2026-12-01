//! Replay `fixtures/lint_configured_line_bounds.mjs` against pinned lint 6.9.8.

use codemirror_lint::{
    Diagnostic, Severity, active_lint_gutter_tooltip, lint_gutter, lint_gutter_markers,
    lint_gutter_tooltip_at, lint_hover_tooltip, lint_tooltip_at, open_lint_gutter_tooltip,
    set_diagnostics_for,
};
use codemirror_state::{Assoc, EditorState, Extension, LINE_SEPARATOR, Transaction};
use codemirror_view::view::tooltips::{HoverSession, HoverSide, HoverTarget, Tooltip};

fn rows(kind: &str) -> impl Iterator<Item = &str> {
    include_str!("fixtures/lint_configured_line_bounds.tsv")
        .lines()
        .filter_map(move |row| {
            let (tag, rest) = row.split_once('\t').unwrap();
            (tag == kind).then_some(rest)
        })
}

fn state(policy: &str, raw: &str, names: &str) -> EditorState {
    let separator = match policy {
        "default" => Extension::default(),
        "lf" => LINE_SEPARATOR.of("\n".into()),
        "cr" => LINE_SEPARATOR.of("\r".into()),
        "crlf" => LINE_SEPARATOR.of("\r\n".into()),
        _ => panic!("unknown fixture policy {policy}"),
    };
    let source = raw.replace("\\r", "\r").replace("\\n", "\n");
    let mut state = EditorState::with_extensions(
        &source,
        Extension::group([separator, lint_gutter(Default::default())]),
    )
    .unwrap();
    let diagnostics = names
        .split(',')
        .enumerate()
        .map(|(index, name)| {
            let from = source.find(name).unwrap();
            let severity = if index % 2 == 0 {
                Severity::Error
            } else {
                Severity::Warning
            };
            Diagnostic::new(from..from + name.len(), severity, name)
        })
        .collect();
    state
        .update(set_diagnostics_for(&state, diagnostics))
        .unwrap();
    assert_eq!(state.text().as_str(), source);
    state
}

#[test]
fn gutter_groups_diagnostics_by_configured_lines_in_publication_order() {
    let mut mismatches = Vec::new();
    for row in rows("gutter") {
        let [policy, raw, names, expected]: [&str; 4] =
            row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let state = state(policy, raw, names);
        let actual = lint_gutter_markers(&state)
            .unwrap()
            .iter(0)
            .map(|mark| {
                let names = mark
                    .value
                    .diagnostics()
                    .iter()
                    .map(|diagnostic| diagnostic.message.as_str())
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{}:{names}", mark.from)
            })
            .collect::<Vec<_>>()
            .join(";");
        if actual != expected {
            mismatches.push(format!("{policy}: got {actual}, expected {expected}"));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn crlf_tooltips_dismiss_on_same_line_edits_across_lone_lf() {
    let mut mismatches = Vec::new();
    for row in rows("hover") {
        let [kind, label, raw, at, before, after]: [&str; 6] =
            row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let mut state = state("crlf", raw, "warn");
        let is_gutter = kind == "gutter";
        let hover = lint_hover_tooltip();
        let open = if is_gutter {
            let plan = lint_gutter_tooltip_at(&state, 0).unwrap().unwrap();
            open_lint_gutter_tooltip(&state, 0, plan).unwrap().unwrap()
        } else {
            let pos = state.text().as_str().find("warn").unwrap() + 1;
            let plan = lint_tooltip_at(&state, pos, Assoc::After).unwrap().unwrap();
            let mut session = HoverSession::default();
            let request = session.activate_hover(
                &state,
                HoverTarget {
                    pos,
                    side: HoverSide::After,
                },
                Some(hover),
                None,
            )[0];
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
            positions.map_or_else(|| "-".into(), |(from, to)| format!("{from}..{to}"))
        };
        state.update(open).unwrap();
        assert_eq!(anchor(&state), before, "opening {kind}: {label}");
        let at = at.parse::<usize>().unwrap();
        state
            .update(Transaction::new(state.changes([(at..at, "é")]).unwrap()))
            .unwrap();
        let actual = anchor(&state);
        if actual != after {
            mismatches.push(format!("{kind}: {label}: got {actual}, expected {after}"));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
