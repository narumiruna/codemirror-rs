use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
};

use codemirror_languages::{
    language::json::{
        JsonUnitScheduler, JsonUnitViewport, JsonUnitViewportError, json_syntax_utf16,
    },
    language_data::json_language,
};
use codemirror_state::{
    ConfigurationError, EditError, SyntaxError, Transaction,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, ChangeSpec, Compartment, EditorSelection,
        EditorState, Extension, StateConfig, StateEffectType, StateField, Text, TextInput,
        TransactionChanges, TransactionExtension, TransactionPlan, TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, ViewUpdate, Viewport, update_listener};
use serde_json::{Value, json};

fn editor(doc: &Text, extension: Extension) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(doc),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap(),
    )
}

fn interval(view: &mut EditorView, range: Range<usize>) -> ViewUpdate {
    let had_visible_ranges = !view.viewport().visible_ranges().is_empty();
    let viewport = Viewport::new(view.state().text(), range, []).unwrap();
    let update = view.set_viewport(viewport).unwrap().unwrap();
    assert_eq!(update.is_empty(), !had_visible_ranges);
    update
}

fn fixture_doc(length: Option<usize>) -> Text {
    let mut line = "  {\"k\":\"".encode_utf16().collect::<Vec<_>>();
    line.extend([0xd800, 0xd83d, 0xde00]);
    line.extend([120; 86]);
    line.extend("\"},\r".encode_utf16());
    let count = length.map_or(2800, |len| (len - 7) / (line.len() + 1));
    let mut lines = vec![line.as_slice(); count + 1];
    lines[0] = &[91];
    if let Some(len) = length {
        let tail = " ".repeat(len - 7 - count * (line.len() + 1)) + "null]";
        let tail = tail.encode_utf16().collect::<Vec<_>>();
        lines.push(&tail);
        Text::from_lines(&lines).unwrap()
    } else {
        lines.extend([&[32, 32, 110, 117, 108, 108][..], &[93]]);
        Text::from_lines(&lines).unwrap()
    }
}

fn edit(view: &mut EditorView, range: Range<usize>, insert: &str) -> ViewUpdate {
    let units = insert.encode_utf16().collect::<Vec<_>>();
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range,
            insert: TextInput::Units(&units),
        }])),
        ..TransactionSpec::default()
    }])
    .unwrap()
}

#[test]
fn pinned_chromium_wakes_targets_and_cold_publication() {
    replay_pinned_chromium_schedule(false);
}

#[test]
fn pinned_chromium_initial_and_edit_prefixes_are_visible_before_idle() {
    replay_pinned_chromium_schedule(true);
}

fn replay_pinned_chromium_schedule(stock: bool) {
    let language = json_language();
    let syntax = if stock {
        // Two native position rounds reach the fixture's cutoff of 1.
        // This is not a conversion from JavaScript's interrupted 20 ms slice.
        language.stock_viewport_extension_utf16(NonZeroUsize::new(2).unwrap())
    } else {
        language.viewport_extension_utf16()
    };
    let slot = Compartment::new();
    let marker = StateEffectType::new();
    let in_wake = Arc::new(AtomicBool::new(false));
    let filter_calls = Arc::new(AtomicUsize::new(0));
    let extender_calls = Arc::new(AtomicUsize::new(0));
    let field = StateField::new(|_| Ok(0), {
        let marker = marker.clone();
        move |marks, update| {
            let plan = update.transaction();
            Ok(marks
                + plan
                    .effects
                    .iter()
                    .filter(|e| e.get(&marker).is_some())
                    .count())
        }
    });
    let callbacks = Arc::new(AtomicUsize::new(0));
    let edits = Arc::new(AtomicUsize::new(0));
    let listener = update_listener({
        let callbacks = callbacks.clone();
        let edits = edits.clone();
        let field = field.clone();
        let in_wake = in_wake.clone();
        let marker = marker.clone();
        move |update| {
            let [step] = update.transactions() else {
                return Ok(());
            };
            let tr = step.transaction();
            if in_wake.load(Relaxed) {
                assert!(
                    tr.annotation(Transaction::add_to_history_annotation())
                        .is_none()
                );
                assert!(!update.doc_changed() && !update.selection_set());
                assert_eq!(update.state().selection(), update.start_state().selection());
                assert_eq!(tr.effects.len(), 2);
                assert!(tr.effects[1].get(&marker).is_some());
                let syntax = json_syntax_utf16(update.state()).unwrap().unwrap();
                if let Some(old) = json_syntax_utf16(update.start_state()).unwrap() {
                    assert!(syntax.parsed_to() > old.parsed_to());
                }
                let n = callbacks.fetch_add(1, Relaxed) + 1;
                assert_eq!(update.state().field(&field).unwrap().as_deref(), Some(&n));
            } else if update.doc_changed() {
                assert!(tr.effects.is_empty());
                let tree = json_syntax_utf16(update.state()).unwrap();
                assert_eq!(tree.is_some(), stock);
                if let Some(tree) = tree {
                    assert_eq!(tree.text(), update.state().text());
                    assert_eq!(tree.parsed_to(), 1);
                }
                edits.fetch_add(1, Relaxed);
            }
            Ok(())
        }
    });
    let hooks = StateConfig::default()
        .with_candidate_filter({
            let calls = filter_calls.clone();
            let in_wake = in_wake.clone();
            move |candidate| {
                if in_wake.load(Relaxed) {
                    assert!(!candidate.plan().doc_changed());
                    assert_eq!(candidate.plan().effects.len(), 1);
                    calls.fetch_add(1, Relaxed);
                }
                Ok(codemirror_state::utf16::CandidateFilterResult::Keep)
            }
        })
        .with_transaction_extender({
            let calls = extender_calls.clone();
            let in_wake = in_wake.clone();
            move |_, plan| {
                let mut extra = TransactionExtension::default();
                if in_wake.load(Relaxed) {
                    assert_eq!(plan.effects.len(), 1);
                    calls.fetch_add(1, Relaxed);
                    extra.effects.push(marker.of(()));
                }
                extra
            }
        });
    let mut current = None;
    for line in include_str!("fixtures/json_unit_schedule.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let step = row["step"].as_str().unwrap();
        let [from, to]: [usize; 2] = serde_json::from_value(row["viewport"].clone()).unwrap();
        let len = row["len"].as_u64().unwrap() as usize;
        let covered: Option<usize> = serde_json::from_value(row["covered"].clone()).unwrap();
        let mount = step.ends_with("mount");
        if mount {
            callbacks.store(0, Relaxed);
            filter_calls.store(0, Relaxed);
            extender_calls.store(0, Relaxed);
            let doc = fixture_doc((step != "mount").then_some(len));
            let mut view = editor(
                &doc,
                Extension::group([
                    slot.of(syntax.clone()),
                    (&field).into(),
                    hooks.clone().into(),
                    listener.clone(),
                ]),
            );
            assert!(covered.is_some_and(|at| at < to));
            let initial = json_syntax_utf16(view.state()).unwrap();
            assert_eq!(
                initial.as_ref().map(|tree| tree.parsed_to()),
                covered.filter(|_| stock)
            );
            interval(&mut view, from..to);
            let scheduler = JsonUnitScheduler::new(&view).unwrap();
            current = Some((view, scheduler));
        }
        let (view, scheduler) = current.as_mut().unwrap();
        let previous = scheduler.idle_work();
        let before = view.state().clone();
        let old_callbacks = callbacks.load(Relaxed);
        let old_edits = edits.load(Relaxed);
        match step {
            _ if mount => {}
            "scroll while pending"
            | "scroll within coverage"
            | "back to covered lookahead"
            | "before edit"
            | "scroll beyond coverage" => {
                scheduler.update(&interval(view, from..to)).unwrap();
                if step == "scroll while pending" {
                    assert_eq!(scheduler.idle_work(), previous);
                    let larger = Text::from_lines(&[&vec![120; len + 1]]).unwrap();
                    let invalid = Viewport::new(&larger, from..len + 1, []).unwrap();
                    assert!(view.set_viewport(invalid).is_err());
                    let foreign = JsonUnitScheduler::new(view).unwrap().idle_work().unwrap();
                    assert!(scheduler.run_idle(view, &foreign, 4096).unwrap().is_none());
                }
            }
            "accepted selection" => {
                let selection = EditorSelection::single(1, 1);
                let update = view
                    .dispatch(&[TransactionSpec {
                        selection: Some(&selection),
                        ..TransactionSpec::default()
                    }])
                    .unwrap();
                assert!(update.selection_set());
                scheduler.update(&update).unwrap();
            }
            "accepted edit" | "edit before detach" => {
                let update = if step == "accepted edit" {
                    edit(view, 0..0, " \n")
                } else {
                    edit(view, 0..1, "\t")
                };
                assert!(update.doc_changed());
                assert_eq!(update.transactions().len(), 1);
                assert_eq!(edits.load(Relaxed), old_edits + 1);
                scheduler.update(&update).unwrap();
                assert!(covered.is_some_and(|at| at < to));
                assert!(json_syntax_utf16(&before).unwrap().is_some());
            }
            "detach" => {
                let update = view
                    .dispatch(&[TransactionSpec {
                        effects: &[slot.reconfigure(Extension::default())],
                        ..TransactionSpec::default()
                    }])
                    .unwrap();
                scheduler.update(&update).unwrap();
                assert!(
                    scheduler
                        .run_idle(view, &previous.unwrap(), 4096)
                        .unwrap()
                        .is_none()
                );
            }
            _ => {
                let ticket = previous.unwrap();
                let rounds = if step == "interrupted" { 1 } else { 4096 };
                let work: Vec<(usize, bool)> = serde_json::from_value(row["work"].clone()).unwrap();
                in_wake.store(true, Relaxed);
                let first = scheduler.run_idle(view, &ticket, rounds).unwrap();
                match work.as_slice() {
                    [] => assert!(first.is_none(), "{step}"),
                    &[(target, done)] => {
                        // Live-round quotas need not finish in one browser wake.
                        let mut ran = first.unwrap();
                        for _ in 0..32 {
                            if !done || ran.published {
                                break;
                            }
                            assert_eq!(ran.target, target.min(len), "{step}");
                            assert!(ran.rounds <= rounds);
                            let next = scheduler.idle_work().unwrap();
                            ran = scheduler.run_idle(view, &next, rounds).unwrap().unwrap();
                        }
                        assert_eq!(ran.target, target.min(len), "{step}");
                        assert!(ran.rounds <= rounds);
                        assert_eq!(ran.published, done, "{step}");
                    }
                    _ => panic!("unexpected work at {step}"),
                }
                assert!(scheduler.run_idle(view, &ticket, rounds).unwrap().is_none());
                in_wake.store(false, Relaxed);
            }
        }
        assert_eq!(view.viewport().interval(), from..to, "{step}");
        assert_eq!(view.state().text().len(), len, "{step}");
        assert_eq!(
            json!(scheduler.idle_work().is_some()),
            row["pending"],
            "{step}"
        );
        let syntax = json_syntax_utf16(view.state()).unwrap();
        let synchronous = mount || matches!(step, "accepted edit" | "edit before detach");
        let before_idle = synchronous || matches!(step, "scroll while pending" | "interrupted");
        let expected = if !stock && before_idle { None } else { covered };
        assert_eq!(syntax.as_ref().map(|s| s.parsed_to()), expected, "{step}");
        if let Some(syntax) = &syntax {
            assert_eq!(syntax.complete(), expected == Some(len), "{step}");
            assert_eq!(syntax.text(), view.state().text());
            // The pin can reuse different fragments on later idle wakes.
            // Compare the actual tree extent only for the synchronous slice.
            if before_idle {
                assert_eq!(
                    json!(syntax.tree().root().range().end),
                    row["treeEnd"],
                    "{step}"
                );
            }
        }
        let browser_publications = row["publications"].as_array().unwrap();
        for published in browser_publications {
            assert_eq!(published["docChanged"], false);
            assert_eq!(published["selectionSet"], false);
            assert_eq!(published["effects"], json!(["syntax", "marker"]));
            assert!(published["addToHistory"].is_null());
            assert_eq!(published["treeEnd"], row["treeEnd"]);
        }
        let n = callbacks.load(Relaxed);
        assert_eq!(n - old_callbacks, browser_publications.len(), "{step}");
        assert_eq!(
            json!(view.state().field(&field).unwrap().as_deref()),
            row["markerCount"]
        );
        assert_eq!(json!(filter_calls.load(Relaxed)), row["filters"]);
        assert_eq!(json!(extender_calls.load(Relaxed)), row["extenders"]);
    }
}

#[test]
fn stored_json_stock_strict_parse_errors_match_the_pin() {
    let strict = json_language().configure(Some(true), None);
    let extension = strict.stock_viewport_extension_utf16(NonZeroUsize::new(32).unwrap());
    for line in include_str!("fixtures/json_strict_stock_viewport.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source: Vec<_> = row["source"].as_str().unwrap().encode_utf16().collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(0, 0),
            extension.clone(),
        );
        let result = if let Some(change) = row["change"].as_array() {
            let from = change[0].as_u64().unwrap() as usize;
            let to = change[1].as_u64().unwrap() as usize;
            let insert: Vec<_> = change[2].as_str().unwrap().encode_utf16().collect();
            let start = state.unwrap();
            let mut view = EditorView::new(start.clone());
            let result = view.dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range: from..to,
                    insert: TextInput::Units(&insert),
                }])),
                ..TransactionSpec::default()
            }]);
            if result.is_err() {
                assert!(view.state().same_snapshot(&start));
            }
            result.map(|_| view.state().clone())
        } else {
            state
        };
        let actual = match result {
            Ok(state) => json!({"length": state.text().len()}),
            Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                SyntaxError::UnexpectedToken { offset, .. },
            ))) => json!({"offset": offset}),
            Err(error) => panic!("unexpected result for {name}: {error:?}"),
        };
        assert_eq!(actual, row["result"], "{name}");
    }
}

#[test]
fn stock_strict_errors_beyond_the_edit_budget_do_not_poison_the_next_revision() {
    let strict = json_language().configure(Some(true), None);
    let extension = strict.stock_viewport_extension_utf16(NonZeroUsize::MIN);
    let doc = Text::from_units(&[91, 48, 93]).unwrap();
    let mut view = editor(&doc, extension);
    let start = view.state().clone();
    let original = json_syntax_utf16(&start).unwrap().unwrap();
    assert!(original.complete());
    let mut scheduler = JsonUnitScheduler::new(&view).unwrap();
    assert!(scheduler.idle_work().is_none());

    let invalid = edit(&mut view, 1..2, "!");
    assert_eq!(invalid.state().text().to_units(), [91, 33, 93]);
    assert!(
        !json_syntax_utf16(invalid.state())
            .unwrap()
            .is_some_and(|tree| tree.complete())
    );
    scheduler.update(&invalid).unwrap();
    let wake = scheduler.idle_work().unwrap();
    assert!(matches!(
        scheduler.run_idle(&mut view, &wake, 16),
        Err(JsonUnitViewportError::Parse(_))
    ));
    assert!(view.state().same_snapshot(invalid.state()));
    assert!(scheduler.idle_work().is_none());

    let repair = edit(&mut view, 1..2, "0");
    // A new revision can publish again. This one-round slice has not
    // validated the entire Array, so the scheduler still has work to do.
    let prefix = json_syntax_utf16(repair.state()).unwrap().unwrap();
    assert!(!prefix.complete());
    assert_eq!(prefix.parsed_to(), 0);
    assert_eq!(prefix.text().to_units(), [91, 48, 93]);
    scheduler.update(&repair).unwrap();
    let wake = scheduler.idle_work().unwrap();
    assert!(
        scheduler
            .run_idle(&mut view, &wake, 16)
            .unwrap()
            .unwrap()
            .published
    );
    let repaired = json_syntax_utf16(view.state()).unwrap().unwrap();
    assert!(repaired.complete());
    assert_eq!(repaired.text().to_units(), [91, 48, 93]);
    assert!(Arc::ptr_eq(
        &original,
        &json_syntax_utf16(&start).unwrap().unwrap()
    ));
}

#[test]
fn stock_prefix_tracks_the_final_candidate_and_rejects_old_publications() {
    let slot = Compartment::new();
    let language = json_language();
    let rounds = NonZeroUsize::new(16).unwrap();
    let hooks = StateConfig::default().with_candidate_filter(|candidate| {
        let mut plan = candidate.plan().clone();
        if !plan.doc_changed() {
            return Ok(CandidateFilterResult::Keep);
        }
        let rejected = json_syntax_utf16(candidate.state()?)?.unwrap();
        assert_eq!(rejected.text().to_units()[0], 33);
        assert!(rejected.parsed_to() < 100);
        plan.changes = ChangeSet::of(
            plan.changes.desc().length(),
            [Change::new(0..1, Text::from_units(&[91])?)],
        )?;
        Ok(CandidateFilterResult::Replace(plan))
    });
    let doc = fixture_doc(Some(4571));
    let mut view = editor(
        &doc,
        Extension::group([
            slot.of(language.stock_viewport_extension_utf16(rounds)),
            hooks.into(),
        ]),
    );
    let start = view.state().clone();
    let mut worker = JsonUnitViewport::default();
    let stage = |worker: &mut JsonUnitViewport, state: &EditorState| {
        assert!(
            worker
                .ensure(state, doc.len(), 8192)
                .unwrap()
                .1
                .unwrap()
                .complete()
        );
        worker.publication_plan(state).unwrap().unwrap()
    };
    let stale = stage(&mut worker, &start);
    let edited = edit(&mut view, 0..1, "!");
    // Equal text does not make this revision interchangeable with the old one.
    assert!(edited.doc_changed());
    assert_eq!(view.state().text(), start.text());
    let prefix = json_syntax_utf16(view.state()).unwrap().unwrap();
    assert!(prefix.parsed_to() < 100 && !prefix.complete());
    assert_eq!(prefix.text(), &doc);
    let next = stale.apply(view.state()).unwrap().state;
    assert!(Arc::ptr_eq(
        &prefix,
        &json_syntax_utf16(&next).unwrap().unwrap()
    ));

    let stale = stage(&mut worker, view.state());
    let configured = language.configure(None, Some("other JSON"));
    view.dispatch(&[TransactionSpec {
        effects: &[slot.reconfigure(configured.stock_viewport_extension_utf16(rounds))],
        ..Default::default()
    }])
    .unwrap();
    let replaced = json_syntax_utf16(view.state()).unwrap().unwrap();
    assert_eq!(replaced.parsed_to(), 3000);
    assert_eq!(replaced.language().name(), "other JSON");
    let next = stale.apply(view.state()).unwrap().state;
    assert!(Arc::ptr_eq(
        &replaced,
        &json_syntax_utf16(&next).unwrap().unwrap()
    ));
}

#[test]
fn unobserved_revision_and_failed_publication_do_not_advance_the_view() {
    let reject = Arc::new(AtomicBool::new(false));
    let field = StateField::new(|_| Ok(0), {
        let reject = reject.clone();
        move |n, update| {
            let count = update.transaction().effects.len();
            if count != 0 && reject.swap(false, Relaxed) {
                Err(ConfigurationError::InvalidFieldData)
            } else {
                Ok(n + count)
            }
        }
    });
    let doc = Text::from_units(&[91, 93]).unwrap();
    let mut view = editor(
        &doc,
        Extension::group([json_language().viewport_extension_utf16(), (&field).into()]),
    );
    let mut scheduler = JsonUnitScheduler::new(&view).unwrap();
    let first = scheduler.idle_work().unwrap();
    let update = edit(&mut view, 0..1, "[");
    assert!(update.doc_changed());
    assert!(
        scheduler
            .run_idle(&mut view, &first, 4096)
            .unwrap()
            .is_none()
    );
    scheduler.update(&update).unwrap();
    assert_eq!(scheduler.idle_work().as_ref(), Some(&first));
    let start = view.state().clone();
    reject.store(true, Relaxed);
    assert!(matches!(
        scheduler.run_idle(&mut view, &first, 4096),
        Err(JsonUnitViewportError::State(_))
    ));
    assert!(view.state().same_snapshot(&start));
    assert!(json_syntax_utf16(view.state()).unwrap().is_none());
    let retry = scheduler.idle_work().unwrap();
    assert_ne!(retry, first);
    let published = scheduler.run_idle(&mut view, &retry, 0).unwrap().unwrap();
    assert!(published.published);
    assert_eq!(published.rounds, 0);
    assert_eq!(view.state().field(&field).unwrap().as_deref(), Some(&1));
    assert!(json_syntax_utf16(view.state()).unwrap().unwrap().complete());
    assert!(json_syntax_utf16(&start).unwrap().is_none());
    assert!(scheduler.idle_work().is_none());
}

#[test]
fn filtered_stage_is_not_published_and_a_rewritten_edit_starts_a_new_revision() {
    for rewrite in [false, true] {
        let call = AtomicBool::new(true);
        let hooks = StateConfig::default().with_candidate_filter(move |candidate| {
            let candidate = candidate.plan();
            if candidate.effects.is_empty() || !call.swap(false, Relaxed) {
                return Ok(CandidateFilterResult::Keep);
            }
            let len = candidate.changes.desc().length();
            let replacement = if rewrite {
                let mut plan = candidate.clone();
                plan.changes = ChangeSet::of(len, [Change::new(1..1, Text::from_units(&[49])?)])?;
                plan
            } else {
                TransactionPlan::new(ChangeSet::of(len, [])?)
            };
            Ok(CandidateFilterResult::Replace(replacement))
        });
        let doc = Text::from_units(&[91, 93]).unwrap();
        let mut view = editor(
            &doc,
            Extension::group([json_language().viewport_extension_utf16(), hooks.into()]),
        );
        let mut scheduler = JsonUnitScheduler::new(&view).unwrap();
        let first = scheduler.idle_work().unwrap();
        let ran = scheduler
            .run_idle(&mut view, &first, 4096)
            .unwrap()
            .unwrap();
        assert!(!ran.published);
        assert!(json_syntax_utf16(view.state()).unwrap().is_none());
        if rewrite {
            assert_eq!(view.state().text().to_units(), [91, 49, 93]);
            assert!(scheduler.idle_work().is_some());
        } else {
            assert_eq!(view.state().text(), &doc);
            assert!(scheduler.idle_work().is_none());
            let selection = EditorSelection::single(1, 1);
            let update = view
                .dispatch(&[TransactionSpec {
                    selection: Some(&selection),
                    ..Default::default()
                }])
                .unwrap();
            scheduler.update(&update).unwrap();
        }
        let next = scheduler.idle_work().unwrap();
        let quota = if rewrite { 4096 } else { 0 };
        let accepted = scheduler
            .run_idle(&mut view, &next, quota)
            .unwrap()
            .unwrap();
        assert!(accepted.published);
        assert_eq!(accepted.rounds > 0, rewrite);
        assert_eq!(
            json_syntax_utf16(view.state()).unwrap().unwrap().text(),
            view.state().text()
        );
    }
}
