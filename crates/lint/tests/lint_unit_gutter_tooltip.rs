//! Replay the pinned Chromium gutter trace in exact UTF-16 units.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use codemirror_lint::lint::{
    Severity,
    utf16::batch::{
        self, Action, Diagnostic, SET_DIAGNOSTICS_EFFECT,
        gutter::{
            LintGutterConfig, LintGutterTooltipContent, LintGutterTooltipPlan,
            active_lint_gutter_tooltip, capture_lint_gutter_tooltip,
            capture_lint_gutter_tooltip_at, close_lint_gutter_tooltip, lint_gutter,
            lint_gutter_markers, lint_gutter_widget_marker, lint_gutter_with_config,
            open_lint_gutter_tooltip, plan_lint_gutter_tooltip_at,
        },
        hover::tooltip_hide_on,
        workers::LintRun,
    },
};
use codemirror_state::{
    EditError,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig,
        StateEffect, Text, TextInput, TransactionPlan,
    },
};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn message(row: &Diagnostic) -> String {
    String::from_utf16(&row.message).unwrap()
}

fn empty(state: &EditorState) -> TransactionPlan {
    TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap())
}

fn apply(state: &mut EditorState, plan: TransactionPlan) {
    *state = plan.apply(state).unwrap().state;
}

fn update(state: &mut EditorState, effects: impl IntoIterator<Item = StateEffect>) {
    let mut plan = empty(state);
    plan.effects.extend(effects);
    apply(state, plan);
}

fn insert(state: &mut EditorState, pos: usize, unit: u16, effect: Option<StateEffect>) {
    let changes = ChangeSet::of(
        state.text().len(),
        [Change::new(pos..pos, state.to_text(&[unit]).unwrap())],
    )
    .unwrap();
    let mut plan = TransactionPlan::new(changes);
    plan.effects.extend(effect);
    apply(state, plan);
}

fn show(state: &mut EditorState, pos: usize, plan: &LintGutterTooltipPlan) {
    let open = open_lint_gutter_tooltip(state, pos, plan).unwrap().unwrap();
    apply(state, open);
}

fn diagnostic(range: std::ops::Range<usize>, severity: Severity, name: &str) -> Arc<Diagnostic> {
    let mut row = Diagnostic::new(range, severity, units(name));
    row.actions
        .push(Action::new(units("Reveal"), |state, range| {
            let mut plan = empty(state);
            plan.selection = Some(EditorSelection::single(range.start, range.end));
            plan.scroll_into_view = true;
            Ok(plan)
        }));
    Arc::new(row)
}

fn capture(state: &EditorState, line: usize) -> Option<LintGutterTooltipContent> {
    capture_lint_gutter_tooltip_at(state, state.text().line(line).unwrap().range.start).unwrap()
}

#[test]
fn captured_rows_actions_and_open_lifecycle_match_chromium() {
    let gutter = Compartment::new();
    let policy = Compartment::new();
    let hide_log = Arc::new(Mutex::new(Vec::new()));
    let hide = |label: &'static str, result| {
        let log = hide_log.clone();
        tooltip_hide_on(Arc::new(move |_, range| {
            log.lock()
                .unwrap()
                .push(format!("{label}:{}..{}", range.start, range.end));
            Some(result)
        }))
    };
    let initial = vec![
        diagnostic(6..12, Severity::Warning, "span"),
        diagnostic(9..11, Severity::Info, "inner"),
        diagnostic(10..11, Severity::Error, "hidden"),
        diagnostic(13..17, Severity::Info, "cross"),
    ];
    let filter = {
        let [span, inner, _, cross] = <[_; 4]>::try_from(initial.clone()).unwrap();
        Arc::new(move |rows: Vec<Arc<Diagnostic>>, _: &EditorState| {
            if rows.iter().any(|row| Arc::ptr_eq(row, &span)) {
                vec![
                    inner.clone(),
                    Arc::new(span.as_ref().clone()),
                    span.clone(),
                    cross.clone(),
                ]
            } else {
                Vec::new()
            }
        })
    };
    let text = Text::from_lines(&[
        &units("😀pre"),
        &[98, 13, 10, 0xd800, 97, 100],
        &units("tail"),
    ])
    .unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::new(&[124, 124], false).into(),
            gutter.of(lint_gutter_with_config(LintGutterConfig {
                tooltip_filter: Some(filter),
                ..Default::default()
            })),
            policy.of(Extension::default()),
            batch::marker_filter(|mut rows, _| {
                rows.retain(|row| row.severity != Severity::Error);
                Ok(rows)
            }),
        ]),
    )
    .unwrap();
    let moved: Vec<_> = initial
        .iter()
        .map(|row| {
            let mut row = row.as_ref().clone();
            row.range = row.range.start + 2..row.range.end + 2;
            Arc::new(row)
        })
        .collect();
    let mut captured = None;
    let mut old_buttons = None;
    let now = Instant::now();
    for expected in include_str!("fixtures/lint_unit_gutter_tooltip.tsv").lines() {
        let step = expected.split('\t').next().unwrap();
        let mut delay = None;
        let mut action = None;
        let event = match step {
            "retained" => Some((0, 0)),
            "copy" => Some((1, 0)),
            "original" => Some((2, 0)),
            "paired" => Some((2, 99)),
            "other line" => Some((3, 99)),
            "mapped" => Some((2, 100)),
            "stale" => Some((2, 200)),
            "stale event still throttles" => Some((2, 299)),
            "restored action" => Some((2, 300)),
            "body-filtered action" => Some((1, 301)),
            _ => None,
        };
        if let Some((row, at)) = event {
            let buttons: &mut LintGutterTooltipPlan = old_buttons.as_mut().unwrap();
            if let Some(plan) = buttons
                .plan_action(&state, row, 0, now + Duration::from_millis(at))
                .unwrap()
            {
                let name = message(&buttons.tooltip().diagnostics[row]);
                let reveal = u8::from(plan.scroll_into_view);
                apply(&mut state, plan);
                let sel = state.selection().main();
                action = Some(format!("{name}:{}..{}:{reveal}", sel.anchor(), sel.head()));
            }
        } else {
            match step {
                "publish" => {
                    update(&mut state, [SET_DIAGNOSTICS_EFFECT.of(initial.clone())]);
                    captured = capture(&state, 2);
                    assert!(capture(&state, 3).is_none());
                    let markers = lint_gutter_markers(&state).unwrap().unwrap();
                    assert_eq!(
                        markers.iter(0).next().unwrap().value.severity(),
                        Severity::Error
                    );
                    assert_eq!(
                        captured
                            .as_ref()
                            .unwrap()
                            .plan(&state)
                            .unwrap()
                            .unwrap()
                            .tooltip()
                            .delay,
                        Duration::from_millis(300)
                    );
                }
                "configure" => update(
                    &mut state,
                    [
                        gutter.reconfigure(lint_gutter_with_config(LintGutterConfig {
                            hover_time: Some(Duration::from_millis(45)),
                            tooltip_filter: Some(Arc::new(|mut rows, _| {
                                rows.reverse();
                                rows
                            })),
                            ..Default::default()
                        })),
                    ],
                ),
                "prefix before pointer entry" => insert(&mut state, 0, b'Z'.into(), None),
                "retained empty capture" => assert!(capture(&state, 3).is_some()), // a new marker would differ
                "open retained capture" => {
                    let plan = captured.as_ref().unwrap().plan(&state).unwrap().unwrap();
                    let rows = &plan.tooltip().diagnostics;
                    assert!(Arc::ptr_eq(&rows[0], &initial[1]));
                    assert_eq!(rows[1], initial[0]);
                    assert!(!Arc::ptr_eq(&rows[1], &initial[0]));
                    assert!(Arc::ptr_eq(&rows[2], &initial[0]));
                    assert!(Arc::ptr_eq(&rows[3], &initial[3]));
                    delay = Some(plan.tooltip().delay);
                    let pos = state.text().line(2).unwrap().range.start;
                    show(&mut state, pos, &plan);
                    old_buttons = Some(plan);
                }
                "edit outside anchor line" => {
                    let before = active_lint_gutter_tooltip(&state).unwrap().unwrap();
                    insert(&mut state, 0, 0xdc00, None);
                    let after = active_lint_gutter_tooltip(&state).unwrap().unwrap();
                    assert!(Arc::ptr_eq(&before.tooltip, &after.tooltip));
                }
                "replace" => update(&mut state, [SET_DIAGNOSTICS_EFFECT.of(moved.clone())]),
                "restore identity" => {
                    update(&mut state, [SET_DIAGNOSTICS_EFFECT.of(initial.clone())])
                }
                "edit after literal LF on anchor line" => insert(&mut state, 12, b'X'.into(), None),
                "explicit close" | "open rebuilt marker" | "reopen for joined update" => {
                    let pos = state.text().line(2).unwrap().range.start;
                    let plan = plan_lint_gutter_tooltip_at(&state, pos).unwrap().unwrap();
                    delay = Some(plan.tooltip().delay);
                    show(&mut state, pos, &plan);
                    if step == "explicit close" {
                        let close = close_lint_gutter_tooltip(&state).unwrap().unwrap();
                        apply(&mut state, close);
                    } else {
                        old_buttons = Some(plan);
                    }
                }
                "configure only" => update(&mut state, [policy.reconfigure(hide("keep", false))]),
                "keep at anchor insertion" => {
                    let active = active_lint_gutter_tooltip(&state).unwrap().unwrap();
                    insert(&mut state, active.position, b'Y'.into(), None);
                }
                "selection only" => {
                    let mut plan = empty(&state);
                    plan.selection = Some(EditorSelection::single(0, 0));
                    apply(&mut state, plan);
                }
                "publication only" => update(&mut state, [SET_DIAGNOSTICS_EFFECT.of(vec![])]),
                "keep beats edit with publication" => insert(
                    &mut state,
                    0,
                    b'W'.into(),
                    Some(SET_DIAGNOSTICS_EFFECT.of(vec![])),
                ),
                "new policy in edit result" => insert(
                    &mut state,
                    0,
                    b'Q'.into(),
                    Some(policy.reconfigure(hide("hide", true))),
                ),
                "reset" => update(
                    &mut state,
                    [
                        policy.reconfigure(Extension::default()),
                        SET_DIAGNOSTICS_EFFECT.of(moved.clone()),
                    ],
                ),
                "edit and publish" => insert(
                    &mut state,
                    0,
                    b'R'.into(),
                    Some(SET_DIAGNOSTICS_EFFECT.of(vec![])),
                ),
                _ => panic!("unknown step {step}"),
            }
        }
        let active = active_lint_gutter_tooltip(&state).unwrap();
        let position = active.as_ref().map(|tip| tip.position.to_string());
        let messages = active.map(|tip| {
            tip.tooltip
                .diagnostics
                .iter()
                .map(|row| message(row))
                .collect::<Vec<_>>()
                .join(",")
        });
        let delay = delay.map(|ms| ms.as_millis().to_string());
        let hides = std::mem::take(&mut *hide_log.lock().unwrap());
        let hides = (!hides.is_empty()).then(|| hides.join(","));
        let actual = [delay, position, messages, action, hides]
            .map(|value| value.unwrap_or_else(|| "-".into()));
        assert_eq!(format!("{step}\t{}", actual.join("\t")), expected);
    }
}

#[test]
fn widget_capture_stale_worker_and_detach_leave_actions_bound_to_sources() {
    let gutter = Compartment::new();
    let text = Text::from_lines(&[&[0xd83d, 0xde00], &[0xd800, 98], &[99]]).unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        gutter.of(lint_gutter(None)),
    )
    .unwrap();
    let row = diagnostic(4..5, Severity::Warning, "inner");
    update(&mut state, [SET_DIAGNOSTICS_EFFECT.of(vec![row.clone()])]);
    assert!(capture_lint_gutter_tooltip_at(&state, 1).unwrap().is_none());
    assert_eq!(
        capture_lint_gutter_tooltip_at(&state, 8).unwrap_err(),
        EditError::InvalidRange
    );
    assert!(lint_gutter_widget_marker(&state, 3..6).unwrap().is_none());
    let marker = lint_gutter_widget_marker(&state, 1..6).unwrap().unwrap();
    let content = capture_lint_gutter_tooltip(&state, &marker)
        .unwrap()
        .unwrap();
    let now = Instant::now();
    let mut buttons = content.plan(&state).unwrap().unwrap();
    assert!(Arc::ptr_eq(&buttons.tooltip().diagnostics[0], &row));
    assert!(buttons.plan_action(&state, 0, 0, now).unwrap().is_none()); // no body lint
    let publish = batch::set_diagnostics(&state, vec![row]).unwrap();
    apply(&mut state, publish);
    let stale = LintRun::start(&state).unwrap().unwrap().finish(vec![]);
    show(&mut state, 1, &buttons); // host block anchor, not the diagnostic's line start
    let changes = ChangeSet::of(7, [Change::new(6..7, state.to_text(&[99]).unwrap())]).unwrap();
    apply(&mut state, TransactionPlan::new(changes)); // equal units, new revision
    apply(&mut state, stale);
    assert_eq!(
        active_lint_gutter_tooltip(&state)
            .unwrap()
            .unwrap()
            .position,
        1
    );
    assert!(
        buttons
            .plan_action(&state, 0, 0, now + Duration::from_millis(100))
            .unwrap()
            .unwrap()
            .scroll_into_view
    );
    update(&mut state, [gutter.reconfigure(Extension::default())]);
    assert!(active_lint_gutter_tooltip(&state).unwrap().is_none());
    assert!(content.plan(&state).unwrap().is_none());
    assert!(
        open_lint_gutter_tooltip(&state, 0, &buttons)
            .unwrap()
            .is_none()
    );
}
