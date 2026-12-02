//! Replay rendered buttons from @codemirror/lint 6.9.8 in Chromium. From the root:
//! `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/lint/tests/fixtures/lint_tooltip_actions.mjs crates/lint/tests/fixtures/lint_tooltip_actions_driver.mjs`
//! The trace includes Chromium event order and default prevention. The first
//! body press and release use trusted pointer events. Gutter events are synthetic.
//! Native hosts own event handling; the replay compares actions and transactions.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use codemirror_lint::{
    Action, Diagnostic, DiagnosticFilter, LintConfig, LintGutterConfig, LintRun, LintSession,
    LintSource, LintState, LintTooltipPlan, Severity, active_lint_gutter_tooltip,
    filter_tooltip_diagnostics, force_linting, gutter_tooltip_list_filter, lint_gutter,
    lint_gutter_markers, lint_gutter_tooltip_at, lint_gutter_widget_marker, lint_tooltip_at,
    linter, marker_filter, marker_list_filter, open_lint_gutter_tooltip, plan_lint_gutter_tooltip,
    plan_lint_gutter_tooltip_at, plan_lint_tooltip_at, run_action, set_diagnostics,
    set_diagnostics_for, tooltip_list_filter,
};
use codemirror_state::{AnnotationType, Assoc, EditorState, Extension, StateContext, Transaction};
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
                gutter_tooltip_list_filter(|mut rows, _| {
                    assert_eq!(rows[0].message, "inner");
                    rows.reverse();
                    rows
                }),
            ]),
        )
        .unwrap();
        state
            .update(set_diagnostics(standard_diagnostics(&annotation)))
            .unwrap();
        let display = lint_gutter_tooltip_at(&state, 8).unwrap().unwrap();
        let mut plan = plan_lint_gutter_tooltip_at(&state, 8).unwrap().unwrap();
        assert_eq!(display.diagnostics[0].message, "span");
        assert_eq!(plan.tooltip().diagnostics[0].actions[0].name, "Fix");
        assert_eq!(plan.tooltip().diagnostics[1].actions[0].name, "Other");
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
    let check_order = |state: &EditorState, expected: [&str; 2]| {
        let mut plan = make_plan(state);
        for (row, expected) in expected.into_iter().enumerate() {
            let tr = plan.plan_action(state, row, 0, now).unwrap().unwrap();
            assert_eq!(tr.annotation(&annotation).unwrap(), expected);
        }
    };
    check_order(&state, ["Earlier:3..4", "Later:6..7"]);
    state
        .update(
            Transaction::default().with_effects([gutter_tooltip_list_filter(|mut rows, _| {
                rows.reverse();
                rows
            })
            .append()]),
        )
        .unwrap();
    check_order(&state, ["Later:6..7", "Earlier:3..4"]);
}

#[test]
fn list_filtered_actions_match_the_pinned_browser() {
    let annotation = AnnotationType::<String>::new();
    let now = Instant::now();
    for case in ["filtered", "gutter-filtered"] {
        let is_gutter = case == "gutter-filtered";
        let mut hidden = diagnostic("hidden", 10..13, &["Hidden"], &annotation);
        hidden.severity = Severity::Error;
        let mut diagnostics = standard_diagnostics(&annotation);
        diagnostics.push(hidden);
        let added = Arc::new(diagnostic("new row", 10..13, &["New"], &annotation));
        let reorder = |mut rows: Vec<Arc<Diagnostic>>, _: &StateContext<'_>| {
            rows.retain(|row| row.message != "hidden");
            rows.reverse();
            rows
        };
        let add_rows = move |mut rows: Vec<Arc<Diagnostic>>, _: &StateContext<'_>| {
            let copy = Arc::new(rows[1].as_ref().clone());
            rows.insert(1, copy);
            rows.push(added.clone());
            rows
        };
        let filters = if is_gutter {
            [
                gutter_tooltip_list_filter(reorder),
                gutter_tooltip_list_filter(add_rows),
            ]
        } else {
            [tooltip_list_filter(reorder), tooltip_list_filter(add_rows)]
        };
        let mut state = EditorState::with_extensions(
            "😀pre\nabcdefgh tail",
            Extension::group(
                [
                    linter(None, LintConfig::default()),
                    lint_gutter(Default::default()),
                ]
                .into_iter()
                .chain(filters),
            ),
        )
        .unwrap();
        state.update(set_diagnostics(diagnostics)).unwrap();

        let mut body_plan = plan(&state, 11);
        let mut gutter_plan = plan_lint_gutter_tooltip_at(&state, 8).unwrap().unwrap();
        let body = lint_tooltip_at(&state, 11, Assoc::After).unwrap().unwrap();
        let gutter = lint_gutter_tooltip_at(&state, 8).unwrap().unwrap();
        assert_eq!(body.range, 10..13);
        assert_eq!(body_plan.tooltip().range, body.range);
        let expected = [
            ("inner", "Other"),
            ("span", "Fix"),
            ("span", "Fix"),
            ("new row", "New"),
        ];
        let unfiltered = [("span", "Fix"), ("inner", "Other"), ("hidden", "Hidden")];
        let check_labels = |rows: &[Diagnostic], expected: &[(&str, &str)]| {
            let labels: Vec<_> = rows
                .iter()
                .map(|d| (d.message.as_str(), d.actions[0].name.as_str()))
                .collect();
            assert_eq!(labels, expected);
        };
        let (body_labels, gutter_labels) = if is_gutter {
            (&unfiltered[..], &expected[..])
        } else {
            (&expected[..], &unfiltered[..])
        };
        check_labels(&body.diagnostics, body_labels);
        check_labels(&body_plan.tooltip().diagnostics, body_labels);
        check_labels(&gutter.diagnostics, gutter_labels);
        check_labels(&gutter_plan.tooltip().diagnostics, gutter_labels);
        assert_eq!(LintState::get(&state).unwrap().panel_diagnostics().len(), 3);
        assert_eq!(
            lint_gutter_markers(&state)
                .unwrap()
                .iter(8)
                .next()
                .unwrap()
                .value
                .severity(),
            Severity::Error
        );

        let mut count = 0;
        for [_, step, _, ms, row, button, visible, trace] in browser_rows(case) {
            if step == "retained input uses live range" {
                edit(&mut state, 0, "é");
            }
            let now = now + Duration::from_millis(ms.parse().unwrap());
            let row = row.parse().unwrap();
            let button = button.parse().unwrap();
            let tr = if is_gutter {
                gutter_plan.plan_action(&state, row, button, now)
            } else {
                body_plan.plan_action(&state, row, button, now)
            }
            .unwrap();
            assert_eq!(visible, "1");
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
        assert_eq!(count, 5, "{case}");
    }
}

#[test]
fn list_filter_can_return_a_live_diagnostic_from_another_line() {
    let annotation = AnnotationType::<String>::new();
    let start = Instant::now();
    for case in ["external", "gutter-external"] {
        let external = Arc::new(Mutex::new(None::<Arc<Diagnostic>>));
        let filter = {
            let external = external.clone();
            move |rows: Vec<Arc<Diagnostic>>, _: &StateContext<'_>| {
                let row = external.lock().unwrap().clone().unwrap();
                assert!(rows.iter().all(|item| !Arc::ptr_eq(item, &row)));
                vec![row]
            }
        };
        let filter = if case == "external" {
            tooltip_list_filter(filter)
        } else {
            gutter_tooltip_list_filter(filter)
        };
        let mut values = standard_diagnostics(&annotation);
        values.push(diagnostic("other line", 4..7, &["Cross"], &annotation));
        let mut state = EditorState::with_extensions(
            "😀pre\nabcdefgh tail",
            Extension::group([
                linter(None, LintConfig::default()),
                lint_gutter(Default::default()),
                filter,
            ]),
        )
        .unwrap();
        state.update(set_diagnostics(values.clone())).unwrap();
        let outside = {
            let lint = LintState::get(&state).unwrap();
            lint.markers().iter(0).next().unwrap().value.diagnostics()[0].clone()
        };
        assert_eq!(outside.message, "other line");
        *external.lock().unwrap() = Some(outside);
        let mut body = plan(&state, 11);
        let mut gutter = plan_lint_gutter_tooltip_at(&state, 8).unwrap().unwrap();
        let mut count = 0;
        for [_, step, _, millis, _, _, _, trace] in browser_rows(case) {
            match step {
                "external mapped diagnostic" => edit(&mut state, 0, "é"),
                "external replaced diagnostic" => {
                    state.update(set_diagnostics(values.clone())).unwrap();
                }
                _ => {}
            }
            let now = start + Duration::from_millis(millis.parse().unwrap());
            let tr = if case == "external" {
                body.plan_action(&state, 0, 0, now)
            } else {
                gutter.plan_action(&state, 0, 0, now)
            }
            .unwrap();
            assert_eq!(
                tr.as_ref()
                    .and_then(|tr| tr.annotation(&annotation))
                    .map(String::as_str),
                browser_action(trace),
                "{case}: {step}"
            );
            count += 1;
        }
        assert_eq!(count, 3, "{case}");
    }
}

#[test]
fn value_filtered_body_rows_stay_metadata_only_with_list_filters() {
    let annotation = AnnotationType::<String>::new();
    let values = standard_diagnostics(&annotation);
    let mut state = EditorState::with_extensions(
        "😀pre\nabcdefgh tail",
        Extension::group([
            // Value filters run first, regardless of where the list filter is registered.
            tooltip_list_filter(|mut rows, _| {
                assert_eq!(rows[0].message, "inner");
                rows.reverse();
                rows
            }),
            linter(
                None,
                LintConfig {
                    tooltip_filter: Some(Arc::new(|mut values, _| {
                        values.reverse();
                        values
                    })),
                    ..Default::default()
                },
            ),
        ]),
    )
    .unwrap();
    assert_eq!(
        filter_tooltip_diagnostics(&state, values.clone())[0].message,
        "span"
    );
    state.update(set_diagnostics(values)).unwrap();
    let mut button_plan = plan(&state, 11);
    assert_eq!(button_plan.tooltip().diagnostics[0].message, "span");
    assert_eq!(button_plan.tooltip().diagnostics[1].message, "inner");
    for row in 0..2 {
        assert!(
            button_plan
                .plan_action(&state, row, 0, Instant::now())
                .unwrap()
                .is_none()
        );
    }
    let span = &LintState::get(&state).unwrap().panel_diagnostics()[0];
    assert!(run_action(&state, span, 0).unwrap().is_some());
}

#[test]
fn empty_list_filters_keep_the_body_segment_but_omit_the_gutter_tooltip() {
    let mut state = EditorState::with_extensions(
        "😀pre\nabcdefgh tail",
        Extension::group([
            linter(None, LintConfig::default()),
            lint_gutter(Default::default()),
            tooltip_list_filter(|_, _| Vec::new()),
            gutter_tooltip_list_filter(|_, _| Vec::new()),
        ]),
    )
    .unwrap();
    state
        .update(set_diagnostics(
            standard_diagnostics(&AnnotationType::new()),
        ))
        .unwrap();
    let mut body = plan(&state, 11);
    assert_eq!(body.tooltip().range, 10..13);
    assert!(body.tooltip().diagnostics.is_empty());
    assert!(
        body.plan_action(&state, 0, 0, Instant::now())
            .unwrap()
            .is_none()
    );
    assert!(plan_lint_gutter_tooltip_at(&state, 8).unwrap().is_none());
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
