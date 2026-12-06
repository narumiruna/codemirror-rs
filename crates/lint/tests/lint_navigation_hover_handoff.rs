//! Replay Chromium with SHA-512-verified @codemirror/lint 6.9.8.
//! Recapture with `crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs`
//! and arguments `<archives> <chrome> @codemirror/lint <fixture.mjs>`.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use codemirror_lint::lint::{
    Severity,
    utf16::batch::{
        Diagnostic,
        hover::{
            active_navigation_hover, lint_hover_tooltip, plan_lint_tooltip_at,
            plan_navigation_hover, tooltip_filter,
        },
        next_diagnostic, set_diagnostics,
    },
};
use codemirror_state::{
    Assoc,
    utf16::{
        CandidateFilterResult, ChangeSet, EditorSelection, EditorState, Extension, StateConfig,
        Text, TextInput, TransactionPlan, TransactionSpec,
    },
};

fn dispatch(state: &EditorState, spec: TransactionSpec<'_>) -> EditorState {
    state
        .prepare_transaction(&[spec])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

fn messages(rows: &[Arc<Diagnostic>]) -> String {
    rows.iter()
        .map(|row| String::from_utf16(&row.message).unwrap())
        .collect::<Vec<_>>()
        .join(",")
}

fn display(rows: &[Arc<Diagnostic>]) -> String {
    if rows.is_empty() {
        "empty".into()
    } else {
        messages(rows)
    }
}

#[test]
fn accepted_navigation_replaces_the_body_hover() {
    let fixture = include_str!("fixtures/lint_navigation_hover_handoff.tsv");
    for mode in ["replace", "empty", "blocked"] {
        let block = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let text = Text::from_lines(&[&[0xd83d, 0xde00, 120], &[122]]).unwrap();
        let filter = StateConfig::default().with_candidate_filter({
            let block = block.clone();
            move |candidate| {
                let proposed = candidate.plan();
                Ok(
                    if block.load(Ordering::Relaxed)
                        && proposed.selection.is_none()
                        && !proposed.effects.is_empty()
                    {
                        CandidateFilterResult::Replace(TransactionPlan::new(ChangeSet::of(
                            candidate.start().text().len(),
                            [],
                        )?))
                    } else {
                        CandidateFilterResult::Keep
                    },
                )
            }
        });
        let tooltip = tooltip_filter(Arc::new({
            let calls = calls.clone();
            move |rows, state| {
                let head = state.selection().main().head();
                calls
                    .lock()
                    .unwrap()
                    .push(format!("{head}:{}", messages(&rows)));
                if mode == "empty" && head == 2 {
                    Vec::new()
                } else {
                    rows
                }
            }
        }));
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            Extension::group([filter.into(), tooltip]),
        )
        .unwrap();
        let publish = set_diagnostics(
            &state,
            vec![
                Arc::new(Diagnostic::new(
                    1..2,
                    Severity::Warning,
                    "range".encode_utf16().collect(),
                )),
                Arc::new(Diagnostic::new(
                    5..5,
                    Severity::Info,
                    "end".encode_utf16().collect(),
                )),
            ],
        )
        .unwrap();
        let mut state = dispatch(&state, publish.as_spec());
        let body = plan_lint_tooltip_at(&state, 5, Assoc::After)
            .unwrap()
            .unwrap();
        let (body_id, show) = body.show();
        for (step, expected) in fixture.lines().filter_map(|row| {
            let (name, row) = row.split_once('\t').unwrap();
            let (step, expected) = row.split_once('\t').unwrap();
            (name == mode).then_some((step, expected))
        }) {
            let mut handled = "-";
            match step {
                "body at EOF" => {
                    state = dispatch(
                        &state,
                        TransactionSpec {
                            effects: std::slice::from_ref(&show),
                            ..TransactionSpec::default()
                        },
                    );
                }
                "next into surrogate" | "next to EOF" => {
                    let next = next_diagnostic(&state).unwrap().unwrap();
                    assert!(next.scroll_into_view);
                    let target = next.selection.as_ref().unwrap().main();
                    state = dispatch(&state, next.as_spec());
                    let activate = plan_navigation_hover(&state, target).unwrap().unwrap();
                    block.store(
                        mode == "blocked" && step == "next into surrogate",
                        Ordering::Relaxed,
                    );
                    state = dispatch(&state, activate.as_spec());
                    block.store(false, Ordering::Relaxed);
                    handled = "1";
                }
                "at lock end" | "past lock end" => {
                    let pos = if step == "at lock end" { 2 } else { 3 };
                    state = dispatch(
                        &state,
                        TransactionSpec {
                            selection: Some(&EditorSelection::single(pos, pos)),
                            ..TransactionSpec::default()
                        },
                    );
                }
                _ => panic!("unknown fixture step: {step}"),
            }
            let mut visible = Vec::new();
            let pointer = lint_hover_tooltip().active(&state).unwrap();
            for tip in pointer.tooltips() {
                assert_eq!(tip.id(), body_id);
                visible.push(display(&body.tooltip().diagnostics));
            }
            if let Some(tip) = active_navigation_hover(&state).unwrap() {
                visible.push(display(&tip.diagnostics));
            }
            let calls = std::mem::take(&mut *calls.lock().unwrap());
            let column = |entries: Vec<String>| {
                if entries.is_empty() {
                    "-".into()
                } else {
                    entries.join("/")
                }
            };
            let main = state.selection().main();
            let actual = format!(
                "{handled}\t{}\t{}\t{}\t{}",
                main.anchor(),
                main.head(),
                column(visible),
                column(calls)
            );
            assert_eq!(actual, expected, "{mode}: {step}");
        }
    }
}
