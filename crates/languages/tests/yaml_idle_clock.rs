use std::{cell::Cell, num::NonZeroUsize, sync::Arc};

use codemirror_languages::{
    language::{
        lezer::{ParseError, SyntaxNode},
        yaml::{
            YamlUnitClockScheduler, YamlUnitIdleClock, YamlUnitIdleStep, YamlUnitViewport,
            YamlUnitViewportError, yaml_syntax_utf16,
        },
    },
    language_data::yaml_language,
};
use codemirror_state::utf16::{
    CandidateFilterResult, ChangePermission, ChangeSpec, Compartment, EditorSelection, EditorState,
    Extension, StateConfig, Text, TextInput, TransactionChanges, TransactionSpec,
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

fn fixed(now_ms: &mut dyn FnMut() -> u64) -> YamlUnitIdleClock<'_> {
    YamlUnitIdleClock {
        now_ms,
        time_remaining_ms: None,
        input_pending: None,
    }
}

fn tree_shape(node: SyntaxNode<'_>) -> String {
    let name = match node.name() {
        ":" | "-" | "," | "[" | "]" => json!(node.name()).to_string(),
        name => name.to_owned(),
    };
    let children: Vec<_> = node.children().map(tree_shape).collect();
    if children.is_empty() {
        name
    } else {
        format!("{name}({})", children.join(","))
    }
}

fn interval(view: &mut EditorView, end: usize) -> ViewUpdate {
    view.set_viewport(Viewport::new(view.state().text(), 0..end, []).unwrap())
        .unwrap()
        .unwrap()
}

fn select(view: &mut EditorView, position: usize) -> ViewUpdate {
    view.dispatch(&[TransactionSpec {
        selection: Some(&EditorSelection::single(position, position)),
        ..Default::default()
    }])
    .unwrap()
}

fn run_at(
    scheduler: &mut YamlUnitClockScheduler,
    view: &mut EditorView,
    now: u64,
    rounds: usize,
) -> Result<Option<YamlUnitIdleStep>, YamlUnitViewportError> {
    scheduler.run_idle(
        view,
        &scheduler.idle_work().unwrap(),
        rounds,
        fixed(&mut || now),
    )
}

fn wake(
    scheduler: &mut YamlUnitClockScheduler,
    view: &mut EditorView,
    row: &Value,
) -> Option<YamlUnitIdleStep> {
    let name = row["name"].as_str().unwrap();
    let finishes = matches!(name, "staged-to-eof" | "resumed-eof");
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
            if finishes { 96 } else { 8 },
            YamlUnitIdleClock {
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
    let native_rounds = if name == "staged-to-eof" {
        // Stock restarted after closing its live parse. Native resumes three
        // rounds of private work, including its YAML tokenizer context.
        assert_eq!(row["rounds"], 83);
        json!(80)
    } else {
        row["rounds"].clone()
    };
    assert_eq!(json!(step.map_or(0, |s| s.rounds)), native_rounds, "{name}");
    assert_eq!(
        json!(scheduler.idle_work().is_some()),
        row["queued"],
        "{name}"
    );
    assert_eq!(
        elapsed.get(),
        row["elapsed"].as_u64().unwrap() - 7 * row["closeRounds"].as_u64().unwrap(),
        "{name}"
    );
    assert_eq!(
        scheduler
            .run_idle(
                view,
                &ticket,
                8,
                fixed(&mut || panic!("stale ticket: {name}"))
            )
            .unwrap(),
        None
    );
    step
}

#[test]
fn pinned_yaml_worker_clock_and_native_readiness() {
    let source: Vec<_> = "root:\n  # lead\n  child:\n    - &a [\""
        .encode_utf16()
        .chain([0xd800, 0xd83d, 0xde00])
        .chain("\", two]\n".encode_utf16())
        .chain("    - *a\n".repeat(12).encode_utf16())
        .collect();
    let language = yaml_language();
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
            Extension::group([slot.of(language.viewport_extension_utf16()), hooks.into()]),
        );
        let scheduler = YamlUnitClockScheduler::new(&view).unwrap();
        (view, scheduler)
    };
    let (mut view, mut scheduler) = create();
    let mut expected = None;
    let reader = YamlUnitViewport::default();
    for line in include_str!("fixtures/yaml_idle_clock.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        if name == "input-interrupt" {
            (view, scheduler) = create();
            expected = None;
        }
        if let Some(report) = view.set_focus(row["focused"].as_bool().unwrap()).unwrap() {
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
                range: 1..2,
                insert: TextInput::Units(&[120]),
            }]),
            "focused-edit-only" => Some([ChangeSpec {
                range: 2..3,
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
                expected = None;
            }
            scheduler.update(&report).unwrap();
        }
        let extension = match name {
            "replacement-blocked" => Some(
                language
                    .configure(None, Some("replacement"))
                    .viewport_extension_utf16(),
            ),
            "detached" => Some(Extension::default()),
            "reattached-blurred" => Some(language.viewport_extension_utf16()),
            _ => None,
        };
        if let Some(extension) = extension {
            expected = None;
            let report = view
                .dispatch(&[TransactionSpec {
                    effects: &[slot.reconfigure(extension)],
                    ..Default::default()
                }])
                .unwrap();
            scheduler.update(&report).unwrap();
        }
        let step = row["now"]
            .is_number()
            .then(|| wake(&mut scheduler, &mut view, &row))
            .flatten();
        let state = view.state();
        let len = state.text().len();
        let syntax = yaml_syntax_utf16(state).unwrap();
        let staged = match name {
            "exhaustion" => {
                // Stock closes at the next position and includes more input.
                assert_eq!(
                    (row["closeAt"].as_u64(), row["treeEnd"].as_u64()),
                    (Some(15), Some(17))
                );
                assert_eq!(row["closeRounds"], 2);
                assert!(row["frontier"].is_null());
                assert_eq!(row["coverage"], 15);
                assert_eq!(
                    tree_shape(syntax.as_ref().unwrap().tree().root()),
                    row["tree"]
                );
                Some((14, 15, false))
            }
            "selection-spends-bonus" => {
                // Stock spends the credit restarting behind its published tree.
                assert_eq!(row["publications"], 1);
                assert_eq!(row["frontier"], 6);
                assert_eq!(row["coverage"], 15);
                let root = syntax.as_ref().unwrap().tree().root();
                let outer = root.children().next().unwrap().children().next().unwrap();
                let nested = outer
                    .children()
                    .next()
                    .unwrap()
                    .children()
                    .find(|node| node.name() == "BlockMapping")
                    .unwrap();
                let comment = nested.children().next().unwrap();
                assert_eq!(comment.name(), "Comment");
                assert_eq!(comment.range(), 8..14);
                assert_eq!(nested.children().nth(1).unwrap().name(), "Pair");
                Some((22, 23, false))
            }
            "spend-last-ms" | "edit-spends-bonus" | "expired-blurred-exhaustion" => {
                assert_eq!(row["coverage"], 6);
                assert_eq!(row["treeEnd"], 8);
                Some((5, 6, false))
            }
            "staged-to-eof" | "resumed-eof" => {
                assert_eq!(row["coverage"], len);
                let units = state.text().to_units();
                let direct = language.parse_utf16(&units).unwrap();
                let root = syntax.as_ref().unwrap().tree().root();
                assert_eq!(tree_shape(root), tree_shape(direct.root()));
                assert_eq!(tree_shape(root), row["tree"]);
                Some((len, len, true))
            }
            _ => None,
        };
        assert_eq!(
            step.is_some_and(|s| s.published),
            staged.is_some(),
            "{name}"
        );
        if staged.is_some() {
            expected = staged;
        }
        assert_eq!(
            syntax
                .as_ref()
                .map(|s| (s.parsed_to(), s.tree().root().range().end, s.complete())),
            expected,
            "{name}"
        );
        assert_eq!(
            json!(scheduler.idle_work().is_some()),
            row["queued"],
            "{name}"
        );
        if let Some((cutoff, _, _)) = expected {
            assert_eq!(syntax.unwrap().text(), state.text());
            assert!(reader.available(state, cutoff).unwrap(), "{name}");
            assert!(!reader.available(state, cutoff + 1).unwrap(), "{name}");
        } else {
            assert!(!reader.available(state, 0).unwrap(), "{name}");
        }
        let complete = expected.is_some_and(|(_, _, complete)| complete);
        assert_eq!(reader.available(state, len).unwrap(), complete, "{name}");
        assert_eq!(row["atEof"], complete, "{name}");
        // Stock starts with a synchronous prefix. At completion it clamps
        // a request past EOF, unlike the exact native readiness check above.
        assert_eq!(row["atCoverage"], name != "detached", "{name}");
        assert_eq!(row["pastCoverage"], complete, "{name}");
    }
}

fn exhaust_after_round(
    scheduler: &mut YamlUnitClockScheduler,
    view: &mut EditorView,
    round: usize,
) -> Result<Option<YamlUnitIdleStep>, YamlUnitViewportError> {
    let now = Cell::new(0);
    let mut done = 0;
    scheduler.run_idle(
        view,
        &scheduler.idle_work().unwrap(),
        round,
        YamlUnitIdleClock {
            now_ms: &mut || now.get(),
            time_remaining_ms: None,
            input_pending: Some(&mut || {
                done += 1;
                if done == round {
                    now.set(3000);
                }
                false
            }),
        },
    )
}

#[test]
fn exhaustion_does_not_stage_without_live_work_or_new_coverage() {
    let source: Vec<_> = "root:\n  # lead\n  child: [one, two]\n"
        .encode_utf16()
        .collect();
    let view = editor(&source, yaml_language().viewport_extension_utf16());
    let mut worker = YamlUnitViewport::default();
    let prefix = worker.force(view.state(), 3, 1).unwrap().unwrap().state;
    for rounds in [0, 1] {
        let start = if rounds == 0 { view.state() } else { &prefix };
        let mut view = EditorView::new(start.clone());
        let mut scheduler = YamlUnitClockScheduler::new(&view).unwrap();
        if rounds == 0 {
            // Reach a stageable frontier without publishing or spending the pool.
            let warm = run_at(&mut scheduler, &mut view, 0, 1).unwrap().unwrap();
            assert_eq!((warm.rounds, warm.published), (1, false));
        }
        let mut reads = 0;
        let mut checks = 0;
        let step = scheduler
            .run_idle(
                &mut view,
                &scheduler.idle_work().unwrap(),
                rounds,
                YamlUnitIdleClock {
                    now_ms: &mut || {
                        reads += 1;
                        if reads <= 2 { 0 } else { 3000 }
                    },
                    time_remaining_ms: None,
                    input_pending: Some(&mut || {
                        checks += 1;
                        true
                    }),
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!((step.rounds, checks), (rounds, rounds));
        assert!(!step.published);
        assert!(view.state().same_snapshot(start));
        assert_eq!(run_at(&mut scheduler, &mut view, 3000, 8).unwrap(), None);
    }
}

#[test]
fn exact_unit_stage_is_private_until_the_host_adopts_it() {
    const TARGET: usize = 3004; // Between the stored CR and the LF separator.
    let mut line: Vec<_> = "key: \"".encode_utf16().collect();
    line.resize(2999, 120);
    line.extend([0xd83d, 0xde00, 0xd800, 34, 13]);
    let mut tail: Vec<_> = "tail: ".encode_utf16().collect();
    tail.extend([120; 1200]);
    let doc = Text::from_lines(&[&line, &tail]).unwrap();
    assert_eq!(doc.to_units()[TARGET - 1..=TARGET], [13, 10]);
    let hooks = StateConfig::default().with_candidate_filter(|candidate| {
        let mut plan = candidate.plan().clone();
        if !plan.effects.is_empty() {
            assert_eq!(
                yaml_syntax_utf16(candidate.state()?)
                    .unwrap()
                    .unwrap()
                    .parsed_to(),
                TARGET
            );
            // Drop the stage the first time. A later selection authorizes retry.
            if candidate.start().selection().main().head() == 0 {
                plan.effects.clear();
                return Ok(CandidateFilterResult::Replace(plan));
            }
        }
        Ok(CandidateFilterResult::Keep)
    });
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                yaml_language().stock_viewport_extension_utf16(NonZeroUsize::MIN),
                hooks.into(),
            ]),
        )
        .unwrap(),
    );
    interval(&mut view, 3000); // Between the two surrogates of the astral scalar.
    let mut scheduler = YamlUnitClockScheduler::new(&view).unwrap();
    assert!(scheduler.idle_work().is_some()); // The lookahead is not complete.
    let ticket = scheduler.idle_work().unwrap();
    scheduler.update(&interval(&mut view, TARGET)).unwrap();
    assert_eq!(scheduler.idle_work(), Some(ticket));
    let initial = yaml_syntax_utf16(view.state()).unwrap().unwrap();
    assert_eq!(initial.parsed_to(), 3000);
    assert!(initial.tree().root().range().end > 3001);

    let step = run_at(&mut scheduler, &mut view, 0, 32).unwrap().unwrap();
    assert_eq!(step.target, TARGET);
    assert!(!step.published);
    assert!(Arc::ptr_eq(
        &initial,
        &yaml_syntax_utf16(view.state()).unwrap().unwrap()
    ));
    assert!(scheduler.idle_work().is_none());
    let reader = YamlUnitViewport::default();
    assert!(reader.available(view.state(), 3000).unwrap());
    assert!(!reader.available(view.state(), TARGET).unwrap());

    scheduler.update(&select(&mut view, 1)).unwrap();
    let step = run_at(&mut scheduler, &mut view, 0, 0).unwrap().unwrap();
    assert_eq!(
        (step.target, step.rounds, step.published),
        (TARGET, 0, true)
    );
    let published = yaml_syntax_utf16(view.state()).unwrap().unwrap();
    assert_eq!(published.parsed_to(), TARGET);
    assert_eq!(published.text(), &doc);
    assert!(reader.available(view.state(), TARGET).unwrap());
    assert!(!reader.available(view.state(), TARGET + 1).unwrap());
}

#[test]
fn strict_live_error_keeps_the_stage_until_the_revision_is_repaired() {
    let source: Vec<_> = "a: one\nb: [two, @]\n".encode_utf16().collect();
    let strict = yaml_language().configure(Some(true), None);
    let error = strict.parse_utf16(&source).unwrap_err();
    assert!(matches!(
        error,
        ParseError::UnexpectedToken { offset: 16, .. }
    ));
    let mut view = editor(&source, strict.viewport_extension_utf16());
    let mut scheduler = YamlUnitClockScheduler::new(&view).unwrap();
    let first = exhaust_after_round(&mut scheduler, &mut view, 4)
        .unwrap()
        .unwrap();
    assert_eq!((first.rounds, first.published), (4, true));
    let prefix = yaml_syntax_utf16(view.state()).unwrap().unwrap();
    assert_eq!((prefix.parsed_to(), prefix.complete()), (5, false));

    scheduler
        .update(&view.set_focus(true).unwrap().unwrap())
        .unwrap();
    let before = view.state().clone();
    assert_eq!(
        run_at(&mut scheduler, &mut view, 31001, 32),
        Err(YamlUnitViewportError::Parse(error))
    );
    assert!(view.state().same_snapshot(&before));
    assert!(Arc::ptr_eq(
        &prefix,
        &yaml_syntax_utf16(view.state()).unwrap().unwrap()
    ));
    assert!(scheduler.idle_work().is_none());
    scheduler.update(&select(&mut view, 1)).unwrap();
    assert_eq!(
        scheduler.run_idle(
            &mut view,
            &scheduler.idle_work().unwrap(),
            32,
            YamlUnitIdleClock {
                now_ms: &mut || 31002,
                time_remaining_ms: Some(&mut || panic!(
                    "cached strict error must not start a slice"
                )),
                input_pending: None,
            },
        ),
        Err(YamlUnitViewportError::Parse(error))
    );

    let report = view
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: 16..17,
                insert: TextInput::Units(&[111, 107]),
            }])),
            ..Default::default()
        }])
        .unwrap();
    assert!(report.doc_changed());
    scheduler.update(&report).unwrap();
    assert!(
        run_at(&mut scheduler, &mut view, 31003, 32)
            .unwrap()
            .unwrap()
            .published
    );
    let repaired = yaml_syntax_utf16(view.state()).unwrap().unwrap();
    assert!(repaired.complete());
    assert_eq!(repaired.parsed_to(), source.len() + 1);
    assert_eq!(repaired.text(), view.state().text());
    assert_eq!(prefix.text().to_units(), source);
}

#[test]
fn clock_path_keeps_the_unit_size_limit_without_rejecting_state_creation() {
    let source = vec![32; (1 << 20) + 1];
    let strict = yaml_language().configure(Some(true), None);
    for extension in [
        strict.viewport_extension_utf16(),
        strict.stock_viewport_extension_utf16(std::num::NonZeroUsize::MIN),
    ] {
        let mut view = editor(&source, extension);
        let mut scheduler = YamlUnitClockScheduler::new(&view).unwrap();
        assert_eq!(
            run_at(&mut scheduler, &mut view, 0, 1),
            Err(YamlUnitViewportError::Parse(ParseError::LimitExceeded {
                offset: 0
            }))
        );
        assert!(yaml_syntax_utf16(view.state()).unwrap().is_none());
    }
}
