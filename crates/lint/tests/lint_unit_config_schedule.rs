//! Replay settings-only invalidation from SHA-512-verified @codemirror/lint 6.9.8.
//! Recapture with `crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs`
//! and arguments `<archives> <chrome> @codemirror/lint <fixture.mjs>`.

use std::{
    future::pending,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use codemirror_lint::lint::{
    Severity,
    utf16::batch::{
        Diagnostic, for_each_diagnostic,
        gutter::{LintGutterConfig, lint_gutter_with_config},
        hover::{tooltip_filter, tooltip_hide_on},
        marker_filter,
        panel::{auto_panel, get_lint_panel},
        providers::{LintConfig, LintSession, LintSource, linter},
        workers::LintBatch,
    },
};
use codemirror_state::utf16::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateEffect, TAB_SIZE,
    Text, TextInput, TransactionPlan,
};
use codemirror_view::view::utf16::{EditorView, TransactionStep, ViewUpdate};

fn change_config(state: &EditorState, effect: StateEffect) -> TransactionPlan {
    let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
    plan.effects.push(effect);
    plan
}

fn dispatch(view: &mut EditorView, plan: TransactionPlan) -> ViewUpdate {
    let step = TransactionStep::apply(plan.prepare(view.state())).unwrap();
    view.update([step]).unwrap().unwrap()
}

#[test]
fn body_settings_reschedule_providers_without_invalidating_live_results() {
    let [
        marker_slot,
        tooltip_slot,
        hide_slot,
        panel_slot,
        gutter_slot,
        unrelated,
    ] = std::array::from_fn(|_| Compartment::new());
    let marker = marker_filter(|mut rows, _| {
        rows.retain(|row| row.severity == Severity::Warning);
        Ok(rows)
    });
    let tooltip = tooltip_filter(Arc::new(|mut rows, _| {
        rows.reverse();
        rows
    }));
    let hide = tooltip_hide_on(Arc::new(|_, _| Some(false)));
    let checks = Arc::new(AtomicUsize::new(0));
    let provider = linter(
        Some(LintSource::asynchronous(|state| {
            let units = state.text().to_units();
            assert_eq!(units.len(), 6);
            assert_eq!(units[0], 0xd83d);
            assert!(matches!(units[1], 0xde00 | 33));
            assert_eq!(units[2..], [97, 13, 10, 0xdc01]);
            pending()
        })),
        LintConfig {
            delay: Some(Duration::from_secs(10)),
            needs_refresh: Some(Arc::new({
                let checks = checks.clone();
                move |_| {
                    checks.fetch_add(1, Ordering::Relaxed);
                    false
                }
            })),
        },
    );
    let text = Text::from_lines(&[&[0xd83d, 0xde00, 97, 13], &[0xdc01]]).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group(
            std::iter::once(provider).chain(
                [
                    &marker_slot,
                    &tooltip_slot,
                    &hide_slot,
                    &panel_slot,
                    &gutter_slot,
                    &unrelated,
                ]
                .map(|slot| slot.of(Extension::default())),
            ),
        ),
    )
    .unwrap();
    let origin = Instant::now();
    let mut session = LintSession::new(&state, origin).unwrap();
    let mut view = EditorView::new(state);
    let mut runs = Vec::<LintBatch>::new();
    for (step, row) in include_str!("fixtures/lint_unit_config_schedule.tsv")
        .lines()
        .enumerate()
    {
        let (label, expected) = row.split_once('\t').unwrap();
        let now = origin + Duration::from_millis(step as u64);
        let state = view.state();
        let plan = match label {
            "initial" => None,
            "install marker filter" | "reuse marker registration" => Some(change_config(
                state,
                marker_slot.reconfigure(marker.clone()),
            )),
            "install tooltip filter" => Some(change_config(
                state,
                tooltip_slot.reconfigure(tooltip.clone()),
            )),
            "install hide callback" => {
                Some(change_config(state, hide_slot.reconfigure(hide.clone())))
            }
            "enable auto panel" => Some(change_config(
                state,
                panel_slot.reconfigure(auto_panel(true)),
            )),
            "gutter settings are independent" => Some(change_config(
                state,
                gutter_slot.reconfigure(lint_gutter_with_config(LintGutterConfig {
                    hover_time: Some(Duration::from_millis(550)),
                    ..LintGutterConfig::default()
                })),
            )),
            "unrelated settings are independent" => Some(change_config(
                state,
                unrelated.reconfigure(TAB_SIZE.of(3.try_into().unwrap())),
            )),
            "tooltip configuration cycle" => {
                let off = change_config(state, tooltip_slot.reconfigure(Extension::default()));
                let off = TransactionStep::apply(off.prepare(state)).unwrap();
                let off_state = &off.transaction().state;
                let on = change_config(off_state, tooltip_slot.reconfigure(tooltip.clone()));
                let on = TransactionStep::apply(on.prepare(off_state)).unwrap();
                let update = view.update([off, on]).unwrap().unwrap();
                session.observe_view(&update, now).unwrap();
                None
            }
            "remove marker filter" => Some(change_config(
                state,
                marker_slot.reconfigure(Extension::default()),
            )),
            "accepted surrogate-interior edit" => Some(TransactionPlan::new(
                ChangeSet::of(
                    state.text().len(),
                    [Change::new(1..2, Text::from_lines(&[&[33]]).unwrap())],
                )
                .unwrap(),
            )),
            label => {
                let run = match label {
                    "old run uses new marker filter" => 1,
                    "old run opens panel" => 2,
                    "new run includes both markers" => 7,
                    "publish edited run" => 8,
                    _ => panic!("unknown fixture step: {label}"),
                };
                let rows =
                    [('a', Severity::Warning), ('b', Severity::Error)].map(|(name, severity)| {
                        Arc::new(Diagnostic::new(
                            1..2,
                            severity,
                            format!("{name}{run}").encode_utf16().collect(),
                        ))
                    });
                runs[run - 1].complete(0, Ok(rows.into()), now).unwrap()
            }
        };
        if let Some(plan) = plan {
            session
                .observe_view(&dispatch(&mut view, plan), now)
                .unwrap();
        }
        if let Some((batch, futures)) = session.force(view.state(), now).unwrap() {
            assert_eq!(futures.len(), 1);
            runs.push(batch);
        }
        let mut rows = Vec::new();
        for_each_diagnostic(view.state(), |range, row| {
            let name = String::from_utf16(&row.message).unwrap();
            rows.push(format!("{name}:{}..{}", range.start, range.end));
        })
        .unwrap();
        let open = u8::from(get_lint_panel(&view).is_some());
        let rows = if rows.is_empty() {
            "-".into()
        } else {
            rows.join(",")
        };
        assert_eq!(
            format!(
                "{}\t{}\t{open}\t{rows}",
                runs.len(),
                checks.load(Ordering::Relaxed)
            ),
            expected,
            "{label}"
        );
    }
}
