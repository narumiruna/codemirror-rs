//! Replay direct publication and gutter marker filtering from @codemirror/lint 6.9.8.
//! `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/lint/tests/fixtures/lint_shared_publication.mjs`

use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

use codemirror_lint::{
    Action, Diagnostic, LintState, Severity, active_lint_gutter_tooltip, gutter_marker_list_filter,
    lint_gutter, lint_hover_tooltip, lint_panel_presentation, open_lint_gutter_tooltip,
    open_lint_panel, plan_lint_gutter_tooltip_at, plan_lint_navigation_hover,
    plan_lint_panel_button, set_shared_diagnostics_effect, set_shared_diagnostics_for,
};
use codemirror_state::{AnnotationType, EditorState, Extension, Transaction};
use codemirror_view::view::{EditorView, gutters::gutter_slots, tooltips::HoverSession};

const SOURCE: &str = "😀lead\nword tail";
const FIXTURE: &str = include_str!("fixtures/lint_shared_publication.tsv");

fn diagnostic(
    message: &'static str,
    range: Range<usize>,
    severity: Severity,
    annotation: &AnnotationType<String>,
) -> Arc<Diagnostic> {
    let annotation = annotation.clone();
    let mut diagnostic = Diagnostic::new(range, severity, message);
    diagnostic.actions.push(Action::new("Fix", move |_, range| {
        Ok(Transaction::default()
            .with_annotation(annotation.of(format!("{message}:{}..{}", range.start, range.end))))
    }));
    Arc::new(diagnostic)
}

fn action(tr: Option<Transaction>, annotation: &AnnotationType<String>) -> String {
    tr.and_then(|tr| tr.annotation(annotation).cloned())
        .unwrap_or_else(|| "-".into())
}

fn insert_prefix(state: &EditorState) -> Transaction {
    Transaction::new(state.changes([(0..0, "é")]).unwrap())
}

#[test]
fn shared_publications_keep_panel_rows_and_actions_live() {
    let annotation = AnnotationType::new();
    let word = diagnostic("word", 9..13, Severity::Warning, &annotation);
    let lead = diagnostic("lead", 4..8, Severity::Info, &annotation);
    let mut view = EditorView::new(EditorState::new(SOURCE));
    let dispatch = |view: &mut EditorView<()>, tr| view.update(tr, (), |_| (None, ())).unwrap();
    assert!(LintState::get(view.state()).is_none());
    let publish = set_shared_diagnostics_for(view.state(), vec![word.clone()]);
    dispatch(&mut view, publish);
    let open = open_lint_panel(view.state()).unwrap();
    dispatch(&mut view, open);
    let button_row = lint_panel_presentation(&view).unwrap().rows[0].id;
    let hover = plan_lint_navigation_hover(view.state(), &mut HoverSession::default(), 9..13)
        .unwrap()
        .unwrap();
    dispatch(&mut view, hover);

    let start = Instant::now();
    let record = |step, ms, view: &EditorView<()>| {
        let live = lint_panel_presentation(view)
            .unwrap()
            .rows
            .iter()
            .any(|row| row.id == button_row);
        let hover = lint_hover_tooltip().active(view.state()).unwrap();
        let tr =
            plan_lint_panel_button(view, button_row, 0, start + Duration::from_millis(ms)).unwrap();
        format!(
            "direct\t{step}\t{}\t{}\t{}",
            u8::from(live),
            u8::from(!hover.tooltips().is_empty()),
            action(tr, &annotation)
        )
    };
    let mut actual = vec![record("initial", 0, &view)];
    let effect = set_shared_diagnostics_effect().of(vec![lead.clone(), word.clone()]);
    dispatch(&mut view, Transaction::default().with_effects([effect]));
    actual.push(record("retained before cutoff", 20, &view));
    actual.push(record("retained at cutoff", 100, &view));
    let change = insert_prefix(view.state());
    dispatch(&mut view, change);
    actual.push(record("mapped", 200, &view));
    let replacement = [lead, word]
        .map(|d| {
            let mut copy = d.as_ref().clone();
            copy.range = d.range.start + 2..d.range.end + 2;
            Arc::new(copy)
        })
        .to_vec();
    let publish = set_shared_diagnostics_for(view.state(), replacement);
    dispatch(&mut view, publish);
    actual.push(record("replaced", 300, &view));
    assert_eq!(actual, expected("direct\t"));
}

#[test]
fn gutter_marker_filter_keeps_retained_diagnostic_actions_live() {
    let annotation = AnnotationType::new();
    let mut state = EditorState::with_extensions(
        SOURCE,
        Extension::group([
            lint_gutter(Default::default()),
            gutter_marker_list_filter(|rows, _| {
                vec![Arc::new(rows[2].as_ref().clone()), rows[1].clone()]
            }),
        ]),
    )
    .unwrap();
    let publish = set_shared_diagnostics_for(
        &state,
        vec![
            diagnostic("hidden", 14..18, Severity::Error, &annotation),
            diagnostic("word", 9..13, Severity::Warning, &annotation),
            diagnostic("copy", 10..11, Severity::Info, &annotation),
        ],
    );
    state.update(publish).unwrap();
    assert_eq!(LintState::get(&state).unwrap().panel_diagnostics().len(), 3);
    let slots = gutter_slots(&state, 2..=2).unwrap();
    let class = &slots[0].rows[0].markers[0].element_class;
    let mut plan = plan_lint_gutter_tooltip_at(&state, 9).unwrap().unwrap();
    let messages = plan
        .tooltip()
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect::<Vec<_>>()
        .join(",");
    state
        .update(
            open_lint_gutter_tooltip(&state, 9, plan.tooltip().clone())
                .unwrap()
                .unwrap(),
        )
        .unwrap();
    let displayed = active_lint_gutter_tooltip(&state).unwrap().plan;
    let start = Instant::now();
    let mut press = |step, state: &EditorState, row, ms| {
        let tr = plan
            .plan_action(state, row, 0, start + Duration::from_millis(ms))
            .unwrap();
        format!("gutter\t{step}\t{}", action(tr, &annotation))
    };
    let mut actual = vec![
        format!("gutter\tfiltered marker\t{class}\t{messages}"),
        press("copied row", &state, 0, 0),
        press("retained row", &state, 1, 0),
    ];
    state.update(insert_prefix(&state)).unwrap();
    let tooltip = active_lint_gutter_tooltip(&state).unwrap();
    assert!(Arc::ptr_eq(&tooltip.plan, &displayed));
    actual.push(press("mapped row", &state, 1, 100));
    assert_eq!(actual, expected("gutter\t"));
}

fn expected(prefix: &str) -> Vec<&'static str> {
    FIXTURE
        .lines()
        .filter(|line| line.starts_with(prefix))
        .collect()
}
