//! Replay rendered buttons from @codemirror/lint 6.9.8 in Chromium. From the root:
//! `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/lint/tests/fixtures/lint_tooltip_actions.mjs crates/lint/tests/fixtures/lint_tooltip_actions_driver.mjs`
//! The trace includes Chromium event order and default prevention. The first
//! body press and release use trusted pointer events. Gutter events are synthetic.
//! Native hosts own event handling; the replay compares actions and transactions.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use codemirror_lint::{
    Action, Diagnostic, DiagnosticFilter, LintConfig, LintGutterConfig, LintRun, LintSession,
    LintSource, LintState, LintTooltipPlan, Severity, active_lint_gutter_tooltip, force_linting,
    lint_gutter, lint_gutter_tooltip_at, lint_gutter_widget_marker, lint_tooltip_at, linter,
    marker_filter, marker_list_filter, open_lint_gutter_tooltip, plan_lint_gutter_tooltip,
    plan_lint_gutter_tooltip_at, plan_lint_tooltip_at, run_action, set_diagnostics,
    set_diagnostics_for,
};
use codemirror_state::{AnnotationType, Assoc, EditorState, Extension, Transaction};
use codemirror_view::view::{
    decorations::{Decoration, ReplaceSpec},
    gutters::GutterWidget,
};

fn diagnostic(
    message: &str,
    range: std::ops::Range<usize>,
    actions: &[&str],
    annotation: &AnnotationType<String>,
) -> Diagnostic {
    let mut diagnostic = Diagnostic::new(range, Severity::Warning, message);
    for &name in actions {
        let name = name.to_owned();
        let annotation = annotation.clone();
        diagnostic
            .actions
            .push(Action::new(name.clone(), move |_, range| {
                Ok(Transaction::default().with_annotation(
                    annotation.of(format!("{name}:{}..{}", range.start, range.end)),
                ))
            }));
    }
    diagnostic
}

fn standard_diagnostics(annotation: &AnnotationType<String>) -> Vec<Diagnostic> {
    vec![
        diagnostic("span", 8..16, &["Fix", "Ignore"], annotation),
        diagnostic("inner", 10..13, &["Other"], annotation),
    ]
}

fn edit(state: &mut EditorState, at: usize, insert: &str) {
    state
        .update(Transaction::new(state.changes([(at..at, insert)]).unwrap()))
        .unwrap();
}

fn plan(state: &EditorState, at: usize) -> LintTooltipPlan {
    plan_lint_tooltip_at(state, at, Assoc::After)
        .unwrap()
        .unwrap()
}

fn browser_rows(case: &str) -> impl Iterator<Item = [&str; 8]> {
    include_str!("fixtures/lint_tooltip_actions.tsv")
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>().try_into().unwrap())
        .filter(move |row: &[&str; 8]| row[0] == case)
}

fn browser_action(trace: &str) -> Option<&str> {
    trace
        .split(',')
        .nth(1)
        .filter(|entry| !entry.starts_with("end:"))
}

#[test]
fn body_actions_match_the_pinned_browser() {
    const SOURCE: &str = "😀pre\nabcdefgh tail";
    let annotation = AnnotationType::<String>::new();
    let now = Instant::now();
    for case in ["live", "late-point", "replacement"] {
        let mut diagnostics = standard_diagnostics(&annotation);
        let mut extensions = vec![linter(None, LintConfig::default())];
        let (source, hit) = match case {
            "late-point" => {
                diagnostics = vec![
                    diagnostic("span", 4..8, &["Fix"], &annotation),
                    diagnostic("point", 6..6, &[], &annotation),
                    diagnostic("tail", 9..13, &[], &annotation),
                ];
                ("😀abcd tail", 7)
            }
            "replacement" => {
                // The browser can publish the same JS object again. Use the
                // native shared marker filter to publish the same Arc again.
                let original = Arc::new(diagnostics[0].clone());
                extensions.push(marker_list_filter(move |mut list, _| {
                    if list.last().is_some_and(|d| d.message == "reuse span") {
                        list.pop();
                        list[0] = original.clone();
                    }
                    list
                }));
                (SOURCE, 11)
            }
            _ => (SOURCE, 11),
        };
        let mut state = EditorState::with_extensions(source, Extension::group(extensions)).unwrap();
        let publish_original = |state: &mut EditorState| {
            let mut values = diagnostics.clone();
            if case == "replacement" {
                values.push(Diagnostic::new(0..0, Severity::Hint, "reuse span"));
            }
            state.update(set_diagnostics(values)).unwrap();
        };
        publish_original(&mut state);
        let mut button_plan = plan(&state, hit);
        let mut count = 0;
        for [_, step, _, ms, row, button, _, trace] in browser_rows(case) {
            match step {
                "independent button" => edit(&mut state, 0, "é"),
                "new button" => button_plan = plan(&state, 13),
                "last matching marker in layer order" => {
                    edit(&mut state, 6, "🦀");
                    let span = &LintState::get(&state).unwrap().panel_diagnostics()[0];
                    // The pre-existing action path still gets the whole span.
                    let panel = run_action(&state, span, 0).unwrap().unwrap();
                    assert_eq!(panel.annotation(&annotation).unwrap(), "Fix:4..12");
                }
                "equal values with shared actions" => {
                    state.update(set_diagnostics(diagnostics.clone())).unwrap();
                }
                "restored identity still throttled" => publish_original(&mut state),
                _ => (),
            }
            let tr = button_plan
                .plan_action(
                    &state,
                    row.parse().unwrap(),
                    button.parse().unwrap(),
                    now + Duration::from_millis(ms.parse().unwrap()),
                )
                .unwrap();
            assert_eq!(
                tr.as_ref()
                    .and_then(|tr| tr.annotation(&annotation))
                    .map(String::as_str),
                browser_action(trace),
                "{case}: {step}"
            );
            if let Some(tr) = tr {
                state.update(tr).unwrap();
            }
            count += 1;
        }
        assert!(count > 0, "no browser rows for {case}");
    }
}

#[test]
fn gutter_actions_match_the_pinned_browser() {
    let annotation = AnnotationType::<String>::new();
    let now = Instant::now();
    for case in ["gutter", "gutter-missing", "gutter-copy"] {
        let mut extensions = vec![
            lint_gutter(LintGutterConfig {
                hover_time: Some(Duration::ZERO),
                ..Default::default()
            }),
            linter(None, LintConfig::default()),
        ];
        match case {
            "gutter-missing" => extensions.push(marker_filter(|d, _| d.message != "span")),
            "gutter-copy" => extensions.push(marker_list_filter(|mut rows, _| {
                // Replace only the first body object with an equal value.
                rows[0] = Arc::new(rows[0].as_ref().clone());
                rows
            })),
            _ => (),
        }
        let mut state =
            EditorState::with_extensions("😀pre\nabcdefgh tail", Extension::group(extensions))
                .unwrap();
        let diagnostics = standard_diagnostics(&annotation);
        state.update(set_diagnostics(diagnostics.clone())).unwrap();
        let body = LintState::get(&state).unwrap().panel_diagnostics();
        assert_eq!(body.len(), if case == "gutter-missing" { 1 } else { 2 });
        let mut plan = plan_lint_gutter_tooltip_at(&state, 8).unwrap().unwrap();
        assert_eq!(plan.tooltip().delay, Duration::ZERO);
        assert_eq!(plan.tooltip().diagnostics[0].message, "span");
        assert_eq!(plan.tooltip().diagnostics[1].message, "inner");
        state
            .update(
                open_lint_gutter_tooltip(&state, 8, plan.tooltip().clone())
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
        let displayed = active_lint_gutter_tooltip(&state).unwrap().plan;
        let mut count = 0;
        for [_, step, _, ms, row, button, visible, trace] in browser_rows(case) {
            match step {
                "gutter uses live body range" => edit(&mut state, 0, "é"),
                "same visible button after replacement" => {
                    state.update(set_diagnostics(diagnostics.clone())).unwrap();
                    let live = LintState::get(&state).unwrap().panel_diagnostics();
                    let panel = run_action(&state, &live[0], 0).unwrap().unwrap();
                    assert_eq!(panel.annotation(&annotation).unwrap(), "Fix:8..16");
                }
                _ => (),
            }
            let tip = active_lint_gutter_tooltip(&state).unwrap();
            assert_eq!(visible, "1");
            assert!(trace.ends_with(",end:1"));
            assert!(Arc::ptr_eq(&tip.plan, &displayed));
            assert_eq!(tip.position, if case == "gutter" { 10 } else { 8 });
            let tr = plan
                .plan_action(
                    &state,
                    row.parse().unwrap(),
                    button.parse().unwrap(),
                    now + Duration::from_millis(ms.parse().unwrap()),
                )
                .unwrap();
            assert_eq!(
                tr.as_ref()
                    .and_then(|tr| tr.annotation(&annotation))
                    .map(String::as_str),
                browser_action(trace),
                "{case}: {step}"
            );
            if let Some(tr) = tr {
                state.update(tr).unwrap();
            }
            count += 1;
        }
        assert!(count > 0, "no browser rows for {case}");
    }
}

#[test]
fn gutter_value_filters_keep_actions_as_display_metadata() {
    let annotation = AnnotationType::<String>::new();
    for (marker, tooltip) in [(true, false), (false, true)] {
        let filter: DiagnosticFilter = Arc::new(|mut values, _| {
            values.reverse();
            values
        });
        let mut state = EditorState::with_extensions(
            "😀pre\nabcdefgh tail",
            Extension::group([
                linter(None, LintConfig::default()),
                lint_gutter(LintGutterConfig {
                    marker_filter: marker.then(|| filter.clone()),
                    tooltip_filter: tooltip.then_some(filter),
                    ..Default::default()
                }),
            ]),
        )
        .unwrap();
        state
            .update(set_diagnostics(standard_diagnostics(&annotation)))
            .unwrap();
        let display = lint_gutter_tooltip_at(&state, 8).unwrap().unwrap();
        let mut plan = plan_lint_gutter_tooltip_at(&state, 8).unwrap().unwrap();
        assert_eq!(display.diagnostics[0].message, "inner");
        assert_eq!(plan.tooltip().diagnostics[0].actions[0].name, "Other");
        assert_eq!(plan.tooltip().diagnostics[1].actions[0].name, "Fix");
        for row in 0..2 {
            assert!(
                plan.plan_action(&state, row, 0, Instant::now())
                    .unwrap()
                    .is_none()
            );
        }
    }
}

#[test]
fn cumulative_publications_keep_gutter_actions_live_and_stale_results_are_ignored() {
    let annotation = AnnotationType::<String>::new();
    let provider = || linter(Some(LintSource::new(|_| Vec::new())), LintConfig::default());
    let mut state = EditorState::with_extensions(
        "😀pre\nabcdefgh tail",
        Extension::group([provider(), lint_gutter(Default::default()), provider()]),
    )
    .unwrap();
    let now = Instant::now();
    let later = now + Duration::from_millis(200);
    let mut session = LintSession::new(&state, now);
    let (mut batch, _) = force_linting(&mut session, &state, now).unwrap();
    let [span, inner] = standard_diagnostics(&annotation).try_into().unwrap();
    assert!(batch.complete(0, Ok(vec![span]), now).unwrap().is_none());
    state.update(batch.take_due(later).unwrap()).unwrap();
    let mut plan = plan_lint_gutter_tooltip_at(&state, 8).unwrap().unwrap();
    state
        .update(batch.complete(1, Ok(vec![inner]), later).unwrap().unwrap())
        .unwrap();
    let tr = plan.plan_action(&state, 0, 0, later).unwrap().unwrap();
    assert_eq!(tr.annotation(&annotation).unwrap(), "Fix:8..16");

    let stale = LintRun::start(&state).unwrap().finish(Vec::new());
    edit(&mut state, 0, "é");
    state.update(stale).unwrap();
    let tr = plan
        .plan_action(&state, 0, 0, later + Duration::from_millis(100))
        .unwrap()
        .unwrap();
    assert_eq!(tr.annotation(&annotation).unwrap(), "Fix:10..18");
    assert_eq!(
        lint_gutter_tooltip_at(&state, 10)
            .unwrap()
            .unwrap()
            .diagnostics
            .len(),
        2
    );
}

#[test]
fn a_widget_gutter_plan_keeps_row_identities_in_line_order() {
    let annotation = AnnotationType::<String>::new();
    let mut state =
        EditorState::with_extensions("é\nab\ncd\nend", lint_gutter(Default::default())).unwrap();
    let diagnostics = vec![
        diagnostic("later", 6..7, &["Later"], &annotation),
        diagnostic("earlier", 3..4, &["Earlier"], &annotation),
    ];
    let block = Decoration::replace(
        Some("widget"),
        ReplaceSpec {
            block: true,
            ..Default::default()
        },
    )
    .try_range(0..9)
    .unwrap();
    let widget = GutterWidget::from_decoration(&block).unwrap();
    let make_plan = |state: &EditorState| {
        let marker = lint_gutter_widget_marker(state, &widget).unwrap().unwrap();
        plan_lint_gutter_tooltip(state, &marker).unwrap().unwrap()
    };
    let now = Instant::now();
    state.update(set_diagnostics(diagnostics.clone())).unwrap();
    let mut no_body = make_plan(&state);
    assert!(no_body.plan_action(&state, 0, 0, now).unwrap().is_none());
    state
        .update(set_diagnostics_for(&state, diagnostics))
        .unwrap();
    assert!(
        no_body
            .plan_action(&state, 0, 0, now + Duration::from_millis(100))
            .unwrap()
            .is_none()
    );
    let mut plan = make_plan(&state);
    for (row, expected) in ["Earlier:3..4", "Later:6..7"].into_iter().enumerate() {
        let tr = plan.plan_action(&state, row, 0, now).unwrap().unwrap();
        assert_eq!(tr.annotation(&annotation).unwrap(), expected);
    }
}

#[test]
fn value_filtered_rows_are_metadata_only() {
    let annotation = AnnotationType::<String>::new();
    let mut state = EditorState::with_extensions(
        "😀pre\nabcdefgh tail",
        linter(
            None,
            LintConfig {
                tooltip_filter: Some(Arc::new(|mut values, _| {
                    let retained = values.pop().unwrap();
                    let cloned = values[0].clone();
                    vec![retained, cloned]
                })),
                ..Default::default()
            },
        ),
    )
    .unwrap();
    state
        .update(set_diagnostics(standard_diagnostics(&annotation)))
        .unwrap();
    let mut button_plan = plan(&state, 11);
    let raw = lint_tooltip_at(&state, 11, Assoc::After).unwrap().unwrap();
    assert_eq!(raw.range, 10..13);
    assert_eq!(raw.range, button_plan.tooltip().range);
    assert_eq!(raw.diagnostics[0].message, "inner");
    assert_eq!(raw.diagnostics[1].message, "span");
    assert_eq!(button_plan.tooltip().diagnostics[1].actions[0].name, "Fix");

    for [_, step, _, _, row, button, _, trace] in browser_rows("filtered") {
        let row = row.parse::<usize>().unwrap();
        // Upstream keeps input object identity in row 0 and rejects row 1's
        // clone. The native value filter cannot express this distinction.
        assert_eq!(browser_action(trace), (row == 0).then_some("Other:10..13"));
        assert!(
            button_plan
                .plan_action(&state, row, button.parse().unwrap(), Instant::now())
                .unwrap()
                .is_none(),
            "{step}"
        );
    }
    let span = &LintState::get(&state).unwrap().panel_diagnostics()[0];
    assert!(run_action(&state, span, 0).unwrap().is_some());
}

#[test]
fn a_bound_button_builds_an_edit_against_the_current_state() {
    let mut state =
        EditorState::with_extensions("abc", linter(None, LintConfig::default())).unwrap();
    let mut diagnostic = Diagnostic::new(1..2, Severity::Warning, "replace b");
    diagnostic
        .actions
        .push(Action::new("Fix", |state, live_range| {
            Ok(Transaction::new(state.changes([(live_range, "B")])?))
        }));
    state.update(set_diagnostics(vec![diagnostic])).unwrap();
    let mut button_plan = plan(&state, 1);
    edit(&mut state, 0, "é");
    let now = Instant::now();
    assert!(
        button_plan
            .plan_action(&state, 1, 0, now)
            .unwrap()
            .is_none()
    );
    assert!(
        button_plan
            .plan_action(&state, 0, 1, now)
            .unwrap()
            .is_none()
    );
    let tr = button_plan.plan_action(&state, 0, 0, now).unwrap().unwrap();
    assert_eq!(state.text().as_str(), "éabc");
    state.update(tr).unwrap();
    assert_eq!(state.text().as_str(), "éaBc");
}
