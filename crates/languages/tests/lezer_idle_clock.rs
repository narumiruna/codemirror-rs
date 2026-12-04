use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, Ordering},
};

use codemirror_languages::{
    language::lezer_grammar::{
        LezerUnitClockScheduler, LezerUnitIdleClock, LezerUnitIdleStep, LezerUnitViewport,
        LezerUnitViewportError, lezer_syntax_utf16,
    },
    language_data::lezer_language,
};
use codemirror_state::{
    ConfigurationError,
    utf16::{
        CandidateFilterResult, ChangePermission, ChangeSpec, Compartment, EditorSelection,
        EditorState, Extension, StateConfig, StateField, TextInput, TransactionChanges,
        TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, ViewUpdate, Viewport};
use serde_json::{Value, json};

fn editor(source: &[u16], extension: Extension) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(source),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap(),
    )
}

fn interval(view: &mut EditorView, end: usize) -> ViewUpdate {
    view.set_viewport(Viewport::new(view.state().text(), 0..end, []).unwrap())
        .unwrap()
        .unwrap()
}

fn fixed(now_ms: &mut dyn FnMut() -> u64) -> LezerUnitIdleClock<'_> {
    LezerUnitIdleClock {
        now_ms,
        time_remaining_ms: None,
        input_pending: None,
    }
}

fn scripted_wake(
    scheduler: &mut LezerUnitClockScheduler,
    view: &mut EditorView,
    row: &Value,
) -> Option<LezerUnitIdleStep> {
    let name = row["name"].as_str().unwrap();
    let start = row["now"].as_u64().unwrap();
    let costs = row["costs"].as_array().unwrap();
    let cost = |i| costs.get(i).and_then(Value::as_u64).unwrap_or(0);
    let deadline = row["deadline"].as_u64();
    let pending_at = row["pendingAt"].as_u64();
    let has_input = row["mode"] == "input";
    let elapsed = Cell::new(0);
    let (mut reads, mut deadline_reads, mut checks) = (0_usize, 0, 0);
    let mut remaining = || {
        deadline_reads += 1;
        deadline.unwrap()
    };
    let mut input = || {
        elapsed.set(elapsed.get() + cost(checks));
        checks += 1;
        Some(checks as u64) == pending_at
    };
    let ticket = scheduler
        .idle_work()
        .unwrap_or_else(|| panic!("no ticket: {name}"));
    let step = scheduler
        .run_idle(
            view,
            &ticket,
            8,
            LezerUnitIdleClock {
                now_ms: &mut || {
                    if !has_input && let Some(i) = reads.checked_sub(2) {
                        elapsed.set(elapsed.get() + cost(i));
                    }
                    reads += 1;
                    start + elapsed.get()
                },
                time_remaining_ms: deadline.map(|_| &mut remaining as &mut dyn FnMut() -> u64),
                input_pending: has_input.then_some(&mut input as &mut dyn FnMut() -> bool),
            },
        )
        .unwrap();
    assert_eq!(json!(deadline_reads), row["deadlineReads"], "{name}");
    assert_eq!(json!(checks), row["inputChecks"], "{name}");
    assert_eq!(json!(step.map(|s| s.target)), row["target"], "{name}");
    assert_eq!(json!(step.map_or(0, |s| s.rounds)), row["rounds"], "{name}");
    assert_eq!(
        reads,
        step.map_or(1, |s| 3 + s.rounds - usize::from(pending_at.is_some())),
        "{name}"
    );
    assert_eq!(
        json!(scheduler.idle_work().is_some()),
        row["queued"],
        "{name}"
    );
    assert_eq!(
        json!(elapsed.get()),
        json!(row["elapsed"].as_u64().unwrap() - 7 * row["closeRounds"].as_u64().unwrap()),
        "{name}"
    );
    assert_eq!(
        scheduler
            .run_idle(
                view,
                &ticket,
                8,
                fixed(&mut || panic!("reused ticket: {name}"))
            )
            .unwrap(),
        None
    );
    step
}

#[test]
fn replays_stock_clock_branches_without_using_stock_closure() {
    let source: Vec<_> = ("@top Main { ".to_owned() + &"Item ".repeat(80) + "}\nItem { 'x' } // ")
        .encode_utf16()
        .chain([0xd800, 0xd83d, 0xde00])
        .collect();
    let slot = Compartment::new();
    let create = || {
        let hooks = StateConfig::default()
            .with_change_filter(|state, plan| {
                if plan.changes.desc().new_length() > state.text().len() {
                    ChangePermission::Reject
                } else {
                    ChangePermission::Allow
                }
            })
            .with_candidate_filter(|candidate| {
                let mut plan = candidate.plan().clone();
                if plan.selection.as_ref() == Some(&EditorSelection::single(2, 2)) {
                    plan.selection = None;
                    Ok(CandidateFilterResult::Replace(plan))
                } else {
                    Ok(CandidateFilterResult::Keep)
                }
            });
        let view = editor(
            &source,
            Extension::group([
                slot.of(lezer_language().viewport_extension_utf16()),
                hooks.into(),
            ]),
        );
        let scheduler = LezerUnitClockScheduler::new(&view).unwrap();
        (view, scheduler)
    };
    let (mut view, mut scheduler) = create();
    let mut expected_native = None;
    for line in include_str!("fixtures/lezer_idle_clock.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        if name == "input-interrupt" {
            (view, scheduler) = create();
            expected_native = None;
        }
        if let Some(report) = view.set_focus(row["focused"].as_bool().unwrap()).unwrap() {
            assert!(!report.doc_changed() && !report.selection_set());
            scheduler.update(&report).unwrap();
        }
        let selection = match name {
            "blurred-selection" => Some(1),
            "filtered-selection" => Some(2),
            "focused-selection" => Some(3),
            "focused-edit-and-selection" => Some(4),
            _ => None,
        }
        .map(|pos| EditorSelection::single(pos, pos));
        let changes = match name {
            "filtered-edit" => Some([ChangeSpec {
                range: 0..0,
                insert: TextInput::Units(&[32]),
            }]),
            "focused-edit-and-selection" => Some([ChangeSpec {
                range: 13..14,
                insert: TextInput::Units(&[120]),
            }]),
            "focused-edit-only" => Some([ChangeSpec {
                range: 14..15,
                insert: TextInput::Units(&[121]),
            }]),
            _ => None,
        };
        if selection.is_some() || changes.is_some() {
            let report = view
                .dispatch(&[TransactionSpec {
                    selection: selection.as_ref(),
                    changes: changes.as_ref().map(|c| TransactionChanges::Specs(c)),
                    ..Default::default()
                }])
                .unwrap();
            assert_eq!(json!(report.doc_changed()), row["changed"], "{name}");
            assert_eq!(json!(report.selection_set()), row["selected"], "{name}");
            if report.doc_changed() {
                let ticket = scheduler.idle_work().unwrap();
                assert_eq!(
                    scheduler
                        .run_idle(
                            &mut view,
                            &ticket,
                            8,
                            fixed(&mut || panic!("unobserved edit"))
                        )
                        .unwrap(),
                    None
                );
                expected_native = None;
            }
            scheduler.update(&report).unwrap();
        }
        let extension = match name {
            "replacement-blocked" => Some(
                lezer_language()
                    .configure(None, Some("replacement"))
                    .viewport_extension_utf16(),
            ),
            "detached" => Some(Extension::default()),
            "reattached-blurred" => Some(lezer_language().viewport_extension_utf16()),
            _ => None,
        };
        if let Some(extension) = extension {
            let ticket = scheduler.idle_work();
            let report = view
                .dispatch(&[TransactionSpec {
                    effects: &[slot.reconfigure(extension)],
                    ..Default::default()
                }])
                .unwrap();
            if let Some(ticket) = &ticket {
                assert_eq!(
                    scheduler
                        .run_idle(
                            &mut view,
                            ticket,
                            8,
                            fixed(&mut || panic!("unobserved configuration"))
                        )
                        .unwrap(),
                    None
                );
            }
            scheduler.update(&report).unwrap();
            if name == "replacement-blocked" {
                assert_eq!(scheduler.idle_work(), ticket);
            }
            expected_native = None;
        }
        let step = row["now"]
            .is_number()
            .then(|| scripted_wake(&mut scheduler, &mut view, &row))
            .flatten();
        let syntax = lezer_syntax_utf16(view.state()).unwrap();
        let coverage = syntax
            .as_ref()
            .map(|s| (s.parsed_to(), s.tree().root().range().end));
        println!("{name}: {step:?} {coverage:?}");
        let staged = match name {
            "exhaustion" => {
                // Stock closed its live parse at 12, reported 12, and returned
                // a tree ending at 16. Native stages at 11 without another round.
                assert_eq!(row["closeAt"], 12);
                assert_eq!(row["coverage"], 12);
                assert_eq!(row["closeRounds"], 2);
                assert_eq!(row["treeEnd"], 16);
                assert!(row["frontier"].is_null());
                Some((11, 12))
            }
            "selection-spends-bonus" => {
                // Stock dispatches even though its restarted parser is behind
                // published coverage. Native resumes its retained live frontier.
                assert_eq!(row["publications"], 1);
                assert_eq!(row["closeRounds"], 0);
                assert_eq!(row["coverage"], 12);
                Some((20, 21))
            }
            "spend-last-ms" | "expired-blurred-exhaustion" => Some((8, 9)),
            "edit-spends-bonus" => Some((11, 12)),
            _ => None,
        };
        assert_eq!(
            step.is_some_and(|s| s.published),
            staged.is_some(),
            "{name}"
        );
        if staged.is_some() {
            expected_native = staged;
        }
        assert_eq!(coverage, expected_native, "{name}");
        if let Some(syntax) = syntax {
            assert!(!syntax.complete());
            assert_eq!(syntax.text(), view.state().text());
        }
    }
}

#[test]
fn zero_rounds_or_redundant_coverage_cannot_stage_on_exhaustion() {
    let source: Vec<_> = "@top Main { Item }\nItem { 'x' }".encode_utf16().collect();
    for rounds in [0, 1] {
        let mut view = editor(&source, lezer_language().viewport_extension_utf16());
        let mut manual = LezerUnitViewport::default();
        let plan = manual.force(view.state(), 3, 1).unwrap().unwrap();
        view = EditorView::new(plan.state);
        let initial = view.state().clone();
        let mut scheduler = LezerUnitClockScheduler::new(&view).unwrap();
        let ticket = scheduler.idle_work().unwrap();
        let (mut reads, mut pending) = (0, 0);
        let ran = scheduler
            .run_idle(
                &mut view,
                &ticket,
                rounds,
                LezerUnitIdleClock {
                    now_ms: &mut || {
                        reads += 1;
                        if reads <= 2 { 0 } else { 3000 }
                    },
                    time_remaining_ms: None,
                    input_pending: Some(&mut || {
                        pending += 1;
                        true
                    }),
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(ran.rounds, rounds);
        assert_eq!(pending, rounds);
        assert!(!ran.published);
        assert!(view.state().same_snapshot(&initial));
    }
}

#[test]
fn exact_targets_round_cap_ready_retry_and_detached_ticket() {
    let mut source: Vec<_> = "// ".encode_utf16().chain([0xd83d, 0xde00]).collect();
    source.extend([120; 1500]);
    source.extend("\n@top Main { ".encode_utf16());
    source.extend("Item ".repeat(21_000).encode_utf16());
    source.push(125);
    let slot = Compartment::new();
    let reject_once = StateField::new(|_| Ok(()), {
        let first_effect = AtomicBool::new(true);
        move |_: &(), update| {
            if !update.transaction().effects.is_empty()
                && first_effect.swap(false, Ordering::Relaxed)
            {
                Err(ConfigurationError::InvalidFieldData)
            } else {
                Ok(())
            }
        }
    });
    let mut view = editor(
        &source,
        Extension::group([
            slot.of(lezer_language().viewport_extension_utf16()),
            (&reject_once).into(),
        ]),
    );
    interval(&mut view, 3);
    let mut scheduler = LezerUnitClockScheduler::new(&view).unwrap();
    let foreign = LezerUnitClockScheduler::new(&view)
        .unwrap()
        .idle_work()
        .unwrap();
    assert_eq!(
        scheduler
            .run_idle(
                &mut view,
                &foreign,
                1,
                fixed(&mut || panic!("foreign ticket"))
            )
            .unwrap(),
        None
    );
    let ticket = scheduler.idle_work().unwrap();
    scheduler.update(&interval(&mut view, 4)).unwrap(); // Between the surrogates.
    assert_eq!(scheduler.idle_work().as_ref(), Some(&ticket));
    assert!(matches!(
        scheduler.run_idle(&mut view, &ticket, 1, fixed(&mut || 0)),
        Err(LezerUnitViewportError::State(_))
    ));
    assert!(lezer_syntax_utf16(view.state()).unwrap().is_none());
    let retry = scheduler.idle_work().unwrap();
    let mut reads = 0;
    let ran = scheduler
        .run_idle(
            &mut view,
            &retry,
            0,
            fixed(&mut || {
                reads += 1;
                1000
            }),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        (ran.target, ran.rounds, ran.published, reads),
        (4, 0, true, 1)
    );
    let syntax = lezer_syntax_utf16(view.state()).unwrap().unwrap();
    assert_eq!(syntax.text().to_units(), source);
    assert_eq!(syntax.parsed_to(), 4);
    assert!(syntax.tree().root().range().end > 4);
    let ticket = scheduler.idle_work().unwrap();
    let ran = scheduler
        .run_idle(&mut view, &ticket, 1, fixed(&mut || 1000))
        .unwrap()
        .unwrap();
    assert_eq!((ran.target, ran.rounds, ran.published), (100_004, 1, false));
    let ticket = scheduler.idle_work().unwrap();
    let report = view
        .dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(Extension::default())],
            ..Default::default()
        }])
        .unwrap();
    scheduler.update(&report).unwrap();
    assert!(scheduler.idle_work().is_none());
    assert_eq!(
        scheduler
            .run_idle(
                &mut view,
                &ticket,
                1,
                fixed(&mut || panic!("detached ticket"))
            )
            .unwrap(),
        None
    );
}
