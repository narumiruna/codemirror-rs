use std::cell::Cell;

use codemirror_languages::{
    language::xml::{
        XmlUnitClockScheduler, XmlUnitIdleClock, XmlUnitIdleStep, XmlUnitViewportError,
        xml_syntax_utf16,
    },
    language_data::xml_language,
};
use codemirror_state::utf16::{
    CandidateFilterResult, ChangePermission, ChangeSpec, Compartment, EditorSelection, EditorState,
    Extension, StateConfig, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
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

fn fixed(now_ms: &mut dyn FnMut() -> u64) -> XmlUnitIdleClock<'_> {
    XmlUnitIdleClock {
        now_ms,
        time_remaining_ms: None,
        input_pending: None,
    }
}

fn wake(
    scheduler: &mut XmlUnitClockScheduler,
    view: &mut EditorView,
    row: &Value,
) -> Option<XmlUnitIdleStep> {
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
            XmlUnitIdleClock {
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
fn pinned_xml_clock_branches_keep_a_separate_native_frontier() {
    let source: Vec<_> = ("<r>".to_owned() + &"<a>xyz</a>".repeat(80) + "</r><!-- ")
        .encode_utf16()
        .chain([0xd800, 0xd83d, 0xde00])
        .chain(" -->".encode_utf16())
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
                slot.of(xml_language().viewport_extension_utf16()),
                hooks.into(),
            ]),
        );
        let scheduler = XmlUnitClockScheduler::new(&view).unwrap();
        (view, scheduler)
    };
    let (mut view, mut scheduler) = create();
    let mut expected = None;
    for line in include_str!("fixtures/xml_idle_clock.jsonl").lines() {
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
                range: 6..7,
                insert: TextInput::Units(&[119]),
            }]),
            "focused-edit-only" => Some([ChangeSpec {
                range: 7..8,
                insert: TextInput::Units(&[118]),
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
                expected = None;
            }
            scheduler.update(&report).unwrap();
        }
        let extension = match name {
            "replacement-blocked" => Some(
                xml_language()
                    .configure(None, Some("replacement"))
                    .viewport_extension_utf16(),
            ),
            "detached" => Some(Extension::default()),
            "reattached-blurred" => Some(xml_language().viewport_extension_utf16()),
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
        let syntax = xml_syntax_utf16(view.state()).unwrap();
        let coverage = syntax
            .as_ref()
            .map(|out| (out.parsed_to(), out.tree().root().range().end));
        let staged = match name {
            "exhaustion" => {
                // Stock closes the live parse at 6; native keeps the job and
                // stages only the cutoff before the next token.
                assert_eq!(row["closeAt"], 6);
                assert_eq!(row["closeRounds"], 2);
                assert_eq!(row["treeEnd"], 9);
                assert!(row["frontier"].is_null());
                Some((5, 6))
            }
            "selection-spends-bonus" => {
                assert_eq!(row["publications"], 1);
                assert_eq!(row["coverage"], 6);
                Some((11, 12))
            }
            "edit-spends-bonus" => Some((5, 6)),
            "spend-last-ms" | "expired-blurred-exhaustion" => Some((2, 3)),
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
        assert_eq!(coverage, expected, "{name}");
        if let Some(out) = syntax {
            assert!(!out.complete());
            assert_eq!(out.text(), view.state().text());
        }
    }
}

#[test]
fn strict_live_error_keeps_the_prefix_and_does_not_reject_repair() {
    let text: Vec<_> = "<root>value".encode_utf16().collect();
    let strict = xml_language().configure(Some(true), None);
    let error = strict.parse_utf16(&text).unwrap_err();
    let mut view = editor(&text, strict.viewport_extension_utf16());
    let mut scheduler = XmlUnitClockScheduler::new(&view).unwrap();
    let ticket = scheduler.idle_work().unwrap();
    let reads = Cell::new(0);
    let first = scheduler.run_idle(
        &mut view,
        &ticket,
        2,
        XmlUnitIdleClock {
            now_ms: &mut || {
                let read = reads.get();
                reads.set(read + 1);
                if read <= 2 { 0 } else { 3000 }
            },
            time_remaining_ms: None,
            input_pending: Some(&mut || false),
        },
    );
    assert!(first.unwrap().unwrap().published);
    let prefix = xml_syntax_utf16(view.state()).unwrap().unwrap();
    assert!(!prefix.complete());
    scheduler
        .update(&view.set_focus(true).unwrap().unwrap())
        .unwrap();
    let accepted = view
        .dispatch(&[TransactionSpec {
            selection: Some(&EditorSelection::single(1, 1)),
            ..Default::default()
        }])
        .unwrap();
    scheduler.update(&accepted).unwrap();
    let ticket = scheduler.idle_work().unwrap();
    let before = view.state().clone();
    assert_eq!(
        scheduler.run_idle(&mut view, &ticket, 24, fixed(&mut || 31001)),
        Err(XmlUnitViewportError::Parse(error))
    );
    assert!(view.state().same_snapshot(&before));
    assert!(std::sync::Arc::ptr_eq(
        &prefix,
        &xml_syntax_utf16(view.state()).unwrap().unwrap()
    ));

    let closer: Vec<_> = "</root>".encode_utf16().collect();
    let repair = view
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: text.len()..text.len(),
                insert: TextInput::Units(&closer),
            }])),
            ..Default::default()
        }])
        .unwrap();
    assert!(repair.doc_changed());
    scheduler.update(&repair).unwrap();
    let ticket = scheduler.idle_work().unwrap();
    assert!(
        scheduler
            .run_idle(&mut view, &ticket, 24, fixed(&mut || 31002))
            .unwrap()
            .unwrap()
            .published
    );
    let syntax = xml_syntax_utf16(view.state()).unwrap().unwrap();
    assert!(syntax.complete());
    assert_eq!(syntax.parsed_to(), text.len() + closer.len());
    assert_eq!(syntax.text(), view.state().text());
}
