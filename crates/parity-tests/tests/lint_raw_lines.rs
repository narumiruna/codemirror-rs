//! Bare lint state replay against SHA-512-pinned @codemirror/lint 6.9.8,
//! @codemirror/state 6.7.6, and @codemirror/view 6.44.0.
//! Capture with `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/parity-tests/tests/fixtures/lint_raw_lines.mjs`.

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, Transaction,
    lint::{
        Diagnostic, Severity, diagnostic_count, for_each_diagnostic, lint_gutter,
        lint_gutter_markers, lint_hover_tooltip, lint_tooltip_at, set_diagnostics_for,
    },
    view::tooltips::{HoverSession, HoverSide, HoverTarget, Tooltip, active_tooltips},
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lint_raw_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn install(case: &Value) -> EditorState {
    let base = lint_gutter(Default::default());
    let extension = match case["separator"].as_str() {
        Some(separator) => Extension::group([base, LINE_SEPARATOR.of(separator.to_owned())]),
        None => base,
    };
    let source = case["source"].as_str().unwrap();
    let mut state = EditorState::with_extensions(source, extension).unwrap();
    let input: Vec<(String, usize, usize)> = serde_json::from_value(case["input"].clone()).unwrap();
    let diagnostics = input
        .into_iter()
        .map(|(message, from, to)| Diagnostic::new(from..to, Severity::Warning, message))
        .collect();
    state
        .update(set_diagnostics_for(&state, diagnostics))
        .unwrap();
    assert_eq!(state.text().as_str(), source);
    state
}

#[test]
fn body_markers_follow_lint_lines_without_the_editor_preset() {
    for case in cases() {
        let state = install(&case);
        let mut entries = Vec::new();
        for_each_diagnostic(&state, |entry| {
            entries.push(json!([
                entry.diagnostic.message,
                entry.range.start,
                entry.range.end
            ]));
        });
        assert_eq!(json!(entries), case["entries"], "{}", case["name"]);
        assert_eq!(json!(diagnostic_count(&state)), case["count"]);
    }
}

#[test]
fn gutter_markers_follow_lint_lines_without_the_editor_preset() {
    for case in cases() {
        let state = install(&case);
        let markers: Vec<_> = lint_gutter_markers(&state)
            .unwrap()
            .iter(0)
            .map(|marker| {
                let names: Vec<_> = marker
                    .value
                    .diagnostics()
                    .iter()
                    .map(|d| &d.message)
                    .collect();
                json!([marker.from, names])
            })
            .collect();
        assert_eq!(json!(markers), case["markers"], "{}", case["name"]);
    }
}

fn hover_ranges(state: &EditorState) -> Value {
    json!(
        active_tooltips(state)
            .into_iter()
            .map(|item| (item.tooltip.pos, item.tooltip.end))
            .collect::<Vec<_>>()
    )
}

#[test]
fn body_hover_dismissal_follows_lint_lines_without_the_editor_preset() {
    for case in cases() {
        let mut state = install(&case);
        let pos: usize = serde_json::from_value(case["hit"].clone()).unwrap();
        let mut session = HoverSession::default();
        let target = HoverTarget {
            pos,
            side: HoverSide::After,
        };
        let request = session.activate_hover(&state, target, Some(lint_hover_tooltip()), None)[0];
        let plan = lint_tooltip_at(&state, pos, Assoc::After).unwrap().unwrap();
        let mut tooltip = Tooltip::new(plan.range.start);
        tooltip.end = Some(plan.range.end);
        let activate = session.complete(&state, request, vec![tooltip]).unwrap();
        state
            .update(Transaction::default().with_effects([activate]))
            .unwrap();
        assert_eq!(hover_ranges(&state), case["initialHover"]);
        for step in case["steps"].as_array().unwrap() {
            let at: usize = serde_json::from_value(step["byte"].clone()).unwrap();
            let insert = step["insert"].as_str().unwrap();
            let edit = ChangeSet::single(Change::new(at..at, insert)).unwrap();
            state.update(Transaction::new(edit)).unwrap();
            assert_eq!(state.text().as_str(), step["text"].as_str().unwrap());
            assert_eq!(
                hover_ranges(&state),
                step["hover"],
                "{}: {step}",
                case["name"]
            );
        }
    }
}
