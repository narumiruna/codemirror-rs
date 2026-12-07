use std::cell::Cell;

use codemirror_languages::{
    language::json::{
        JsonUnitClockScheduler, JsonUnitIdleClock, JsonUnitIdleStep, JsonUnitViewport,
        json_syntax_utf16,
    },
    language_data::json_language,
};
use codemirror_state::utf16::{
    CandidateFilterResult, ChangeSpec, EditorSelection, EditorState, Extension, StateConfig,
    TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

fn editor(doc: &str, end: usize) -> EditorView {
    clock_editor(doc, end, false)
}
fn clock_editor(doc: &str, end: usize, timed: bool) -> EditorView {
    let hooks = StateConfig::default().with_candidate_filter(|candidate| {
        let mut plan = candidate.plan().clone();
        if plan.selection.as_ref() == Some(&EditorSelection::single(2, 2)) {
            plan.selection = None;
            Ok(CandidateFilterResult::Replace(plan))
        } else {
            Ok(CandidateFilterResult::Keep)
        }
    });
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        Extension::group([
            if timed {
                let clock = std::sync::atomic::AtomicU64::new(0);
                json_language().timed_viewport_extension_utf16(move || {
                    clock.fetch_add(21, std::sync::atomic::Ordering::Relaxed)
                })
            } else {
                JsonUnitClockScheduler::view_worker()
                    .with_syntax(json_language().viewport_extension_utf16())
            },
            hooks.into(),
        ]),
    )
    .unwrap();
    let state = if timed {
        assert_eq!(json_syntax_utf16(&state).unwrap().unwrap().parsed_to(), 1);
        state
    } else {
        JsonUnitViewport::default()
            .force(&state, 1, 2)
            .unwrap()
            .unwrap()
            .state
    };
    let mut view = EditorView::new(state);
    view.set_viewport(Viewport::new(view.state().text(), 0..end, []).unwrap())
        .unwrap();
    view
}

fn scripted_wake(view: &mut EditorView, row: &Value) -> Option<JsonUnitIdleStep> {
    let has_input = row["name"].as_str().unwrap().starts_with("input-");
    let starting_time = row["now"].as_u64().unwrap();
    let costs = row["costs"].as_array().unwrap();
    let cost = |i| costs.get(i).and_then(Value::as_u64).unwrap_or(0);
    let deadline = row["deadline"].as_u64();
    let pending_at = row["pendingAt"].as_u64();
    let elapsed = Cell::new(0);
    let mut reads = 0_usize;
    let mut deadline_reads = 0;
    let mut input_checks = 0;
    let scheduler = JsonUnitClockScheduler::view_worker();
    let work = scheduler
        .pending(view)
        .unwrap()
        .unwrap_or_else(|| panic!("no ticket: {}", row["name"]));
    let mut remaining = || {
        deadline_reads += 1;
        deadline.unwrap()
    };
    let mut input = || {
        elapsed.set(elapsed.get() + cost(input_checks));
        input_checks += 1;
        Some(input_checks as u64) == pending_at
    };
    let step = scheduler
        .run(
            view,
            &work,
            8,
            JsonUnitIdleClock {
                // Advance synthetic time at the observation point for each native
                // round. This tests policy, not the cost of native vs. LR work.
                now_ms: &mut || {
                    if !has_input && let Some(i) = reads.checked_sub(2) {
                        elapsed.set(elapsed.get() + cost(i));
                    }
                    reads += 1;
                    starting_time + elapsed.get()
                },
                time_remaining_ms: deadline.map(|_| &mut remaining as &mut dyn FnMut() -> u64),
                input_pending: has_input.then_some(&mut input as &mut dyn FnMut() -> bool),
            },
        )
        .unwrap();
    assert_eq!(
        json!(deadline_reads),
        row["deadlineReads"],
        "{}",
        row["name"]
    );
    assert_eq!(json!(input_checks), row["inputChecks"], "{}", row["name"]);
    assert_eq!(
        reads,
        step.map_or(1, |step| 3 + step.rounds
            - usize::from(pending_at.is_some())),
        "{}",
        row["name"]
    );
    assert_eq!(
        json!(step.map(|step| step.target)),
        row["target"],
        "{}",
        row["name"]
    );
    assert_eq!(
        json!(step.map_or(0, |step| step.rounds)),
        row["rounds"],
        "{}",
        row["name"]
    );
    assert_eq!(
        json!(scheduler.pending(view).unwrap().is_some()),
        row["queued"],
        "{}",
        row["name"]
    );
    let syntax = json_syntax_utf16(view.state()).unwrap();
    let observed = json!({"name": row["name"], "rounds": step.map_or(0, |step| step.rounds),
        "clockReads": reads, "deadlineReads": deadline_reads, "inputChecks": input_checks,
        "elapsed": elapsed.get(), "published": step.is_some_and(|step| step.published),
        "coverage": syntax.as_ref().map(|syntax| syntax.parsed_to()),
        "treeEnd": syntax.as_ref().map(|syntax| syntax.tree().root().range().end)});
    println!("{observed}");
    step
}

#[test]
fn stock_clock_policy_reaches_the_same_yield_branches() {
    replay_clock(false)
}
#[test]
fn hosted_init_edit_and_idle_clock_publish_the_pinned_prefixes() {
    replay_clock(true)
}
fn replay_clock(timed: bool) {
    let doc = "[0,1,2,3,4,5,6,7,8,9]";
    let mut view = clock_editor(doc, doc.len(), timed);
    for row in include_str!("fixtures/json_idle_clock.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let selection = match name {
            "blurred-selection" => Some(1),
            "focus-and-rejected-selection" => Some(2),
            "focused-selection" => Some(3),
            _ => None,
        };
        if matches!(name, "deadline-margin" | "input-interrupt") {
            view = clock_editor(doc, doc.len(), timed);
        }
        if let Some(update) = view.set_focus(row["focused"].as_bool().unwrap()).unwrap() {
            assert!(!update.doc_changed() && !update.selection_set());
        }
        if let Some(pos) = selection {
            let update = view
                .dispatch(&[TransactionSpec {
                    selection: Some(&EditorSelection::single(pos, pos)),
                    ..TransactionSpec::default()
                }])
                .unwrap();
            assert_eq!(update.selection_set(), pos != 2);
        }
        if name == "focused-edit" {
            let update = view
                .dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: 19..20,
                        insert: TextInput::Units(&[b'4' as u16]),
                    }])),
                    ..TransactionSpec::default()
                }])
                .unwrap();
            assert!(update.doc_changed());
        }
        let before = view.state().clone();
        let step = scripted_wake(&mut view, &row);
        assert_eq!(
            json!(usize::from(if timed {
                !before.same_snapshot(view.state())
            } else {
                step.is_some_and(|step| step.published)
            })),
            row["publications"],
            "{name}"
        );
        if timed {
            let syntax = json_syntax_utf16(view.state()).unwrap().unwrap();
            assert_eq!(
                json!([syntax.parsed_to(), syntax.tree().root().range().end]),
                json!([row["coverage"], row["treeEnd"]]),
                "{name}"
            );
            continue;
        }
        // On a fresh job, both witnesses cover the same prefix. On resumption
        // after exhaustion the stock parser restarts from fragments, but the
        // native parser keeps its live frontier. The edit's initial prefix is
        // also a separate policy from clocked work.
        if matches!(
            name,
            "initial-exhaustion"
                | "deadline-margin"
                | "deadline-floor"
                | "blurred-keeps-old-pool"
                | "input-interrupt"
                | "input-api-disables-deadline"
        ) {
            let syntax = json_syntax_utf16(view.state()).unwrap().unwrap();
            assert_eq!(json!(syntax.parsed_to()), row["coverage"], "{name}");
            assert_eq!(
                json!(syntax.tree().root().range().end),
                row["treeEnd"],
                "{name}"
            );
        }
        match name {
            "focused-selection" | "last-millisecond" => {
                let expected = if name == "focused-selection" {
                    (6, 7)
                } else {
                    (13, 14)
                };
                let syntax = json_syntax_utf16(view.state()).unwrap().unwrap();
                assert_eq!(
                    (syntax.parsed_to(), syntax.tree().root().range().end),
                    expected,
                    "{name}"
                );
            }
            "focused-edit" => assert!(json_syntax_utf16(view.state()).unwrap().is_none()),
            _ => {}
        }
    }
}

fn fixed_clock(now_ms: &mut dyn FnMut() -> u64) -> JsonUnitIdleClock<'_> {
    JsonUnitIdleClock {
        now_ms,
        input_pending: None,
        time_remaining_ms: None,
    }
}

#[test]
fn clock_wakes_use_native_targets_and_a_hard_round_cap() {
    let source = "[".to_owned() + &"0,".repeat(51_100) + "0]";
    let mut view = editor(&source, 3);
    let mut scheduler = JsonUnitClockScheduler::new(&view).unwrap();
    let foreign = JsonUnitClockScheduler::new(&view)
        .unwrap()
        .idle_work()
        .unwrap();
    assert_eq!(
        scheduler
            .run_idle(
                &mut view,
                &foreign,
                32,
                JsonUnitIdleClock {
                    now_ms: &mut || panic!("foreign ticket sampled the clock"),
                    input_pending: None,
                    time_remaining_ms: None,
                }
            )
            .unwrap(),
        None
    );
    let work = scheduler.idle_work().unwrap();
    let mut now = || 1;
    let step = scheduler
        .run_idle(&mut view, &work, 0, fixed_clock(&mut now))
        .unwrap()
        .unwrap();
    assert_eq!((step.target, step.rounds, step.published), (3, 0, false));
    assert_eq!(
        scheduler
            .run_idle(
                &mut view,
                &work,
                32,
                fixed_clock(&mut || panic!("consumed ticket sampled the clock"))
            )
            .unwrap(),
        None
    );
    let work = scheduler.idle_work().unwrap();
    let step = scheduler
        .run_idle(&mut view, &work, 32, fixed_clock(&mut now))
        .unwrap()
        .unwrap();
    assert_eq!(step.target, 3);
    assert!(step.published);
    let next = scheduler.idle_work().unwrap();
    let step = scheduler
        .run_idle(&mut view, &next, 1, fixed_clock(&mut now))
        .unwrap()
        .unwrap();
    assert_eq!(
        (step.target, step.rounds, step.published),
        (100_003, 1, false)
    );
}
