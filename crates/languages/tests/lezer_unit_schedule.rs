use codemirror_languages::{
    language::lezer_grammar::{
        LezerUnitScheduler, LezerUnitViewport, LezerUnitViewportError, lezer_syntax_utf16,
    },
    language_data::lezer_language,
};
use codemirror_state::{
    ConfigurationError, Transaction,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, Compartment, EditorSelection,
        EditorState, Extension, StateConfig, StateEffectType, StateField, Text, TextInput,
        TransactionChanges, TransactionExtension, TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, ViewUpdate, Viewport, update_listener};
use serde_json::Value;
use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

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
    // The host must forward these reports too: the interval changed but
    // neither the visible range list nor any effective measurement changed.
    assert_eq!(update.is_empty(), !had_visible_ranges);
    update
}

fn fixture_doc() -> Text {
    let head: Vec<_> = "@top Main { Item* }".encode_utf16().collect();
    let tail: Vec<_> = "Item { 'x' }".encode_utf16().collect();
    let mut line = vec![47, 47, 32, 0xd800, 0xd83d, 0xde00, 13];
    line.extend([120; 86]);
    let mut lines: Vec<&[u16]> = vec![&line; 2802];
    lines[0] = &head;
    lines[2801] = &tail;
    Text::from_lines(&lines).unwrap()
}

#[test]
fn pinned_chromium_wake_and_target_trace() {
    replay_schedule(false);
}

#[test]
fn pinned_chromium_stock_initial_and_edit_prefixes() {
    replay_schedule(true);
}

fn replay_schedule(stock: bool) {
    let language = lezer_language();
    let extension = if stock {
        // Two native rounds match both interrupted browser edit prefixes in
        // this document. This is not a conversion from a 20 ms slice.
        language.stock_viewport_extension_utf16(NonZeroUsize::new(2).unwrap())
    } else {
        language.viewport_extension_utf16()
    };
    let slot = Compartment::new();
    let mut view = editor(
        &fixture_doc(),
        Extension::group([
            slot.of(extension),
            StateConfig::default()
                .with_change_filter(|_, _| ChangePermission::Reject)
                .into(),
        ]),
    );
    let mut scheduler = None;
    for line in include_str!("fixtures/lezer_unit_schedule.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let step = row["step"].as_str().unwrap();
        let [from, to]: [usize; 2] = serde_json::from_value(row["viewport"].clone()).unwrap();
        let covered: Option<usize> = serde_json::from_value(row["covered"].clone()).unwrap();
        if step == "mount" {
            interval(&mut view, from..to);
            if !stock {
                // Only the manual attachment needs a host publication at mount.
                assert!(lezer_syntax_utf16(view.state()).unwrap().is_none());
                let mut manual = LezerUnitViewport::default();
                manual.ensure(view.state(), covered.unwrap(), 4096).unwrap();
                let plan = manual.publication_plan(view.state()).unwrap().unwrap();
                view.dispatch_prepared(plan.prepare(&view.state().clone()))
                    .unwrap();
            }
            scheduler = Some(LezerUnitScheduler::new(&view).unwrap());
        }
        let scheduler = scheduler.as_mut().unwrap();
        let previous_work = scheduler.idle_work();
        let previous_state = view.state().clone();
        match step {
            "mount" => {}
            "scroll while pending"
            | "scroll within coverage"
            | "back to covered lookahead"
            | "before edit"
            | "scroll beyond coverage" => {
                scheduler.update(&interval(&mut view, from..to)).unwrap();
                if step == "scroll while pending" {
                    assert_eq!(scheduler.idle_work(), previous_work);
                }
            }
            "accepted selection" => {
                let update = view
                    .dispatch(&[TransactionSpec {
                        selection: Some(&EditorSelection::single(1, 1)),
                        ..TransactionSpec::default()
                    }])
                    .unwrap();
                assert!(update.selection_set());
                scheduler.update(&update).unwrap();
            }
            "accepted edit" | "edit before detach" => {
                let change = if step == "accepted edit" {
                    let units: Vec<u16> = serde_json::from_value(row["insert"].clone()).unwrap();
                    let (lf, content) = units.split_last().unwrap();
                    assert_eq!(*lf, 10);
                    Change::new(0..0, Text::from_lines(&[content, &[]]).unwrap())
                } else {
                    Change::new(3..4, Text::from_units(&[97]).unwrap())
                };
                let changes = ChangeSet::of(view.state().text().len(), [change]).unwrap();
                let spec = TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&changes)),
                    ..TransactionSpec::default()
                };
                let rejected = view.dispatch(&[spec]).unwrap();
                assert!(!rejected.doc_changed());
                assert!(Arc::ptr_eq(
                    &lezer_syntax_utf16(rejected.state()).unwrap().unwrap(),
                    &lezer_syntax_utf16(&previous_state).unwrap().unwrap()
                ));
                scheduler.update(&rejected).unwrap();
                assert_eq!(scheduler.idle_work(), previous_work);
                let update = view
                    .dispatch(&[TransactionSpec {
                        unfiltered: true,
                        ..spec
                    }])
                    .unwrap();
                assert!(update.doc_changed());
                let [edit] = update.transactions() else {
                    panic!("one edit expected")
                };
                assert!(edit.transaction().effects.is_empty());
                scheduler.update(&update).unwrap();
                assert!(lezer_syntax_utf16(&previous_state).unwrap().is_some());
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
                        .run_idle(&mut view, &previous_work.unwrap(), 4096)
                        .unwrap()
                        .is_none()
                );
            }
            _ => {
                let ticket = previous_work.unwrap();
                let rounds = if step == "interrupted" { 1 } else { 4096 };
                let ran = scheduler.run_idle(&mut view, &ticket, rounds).unwrap();
                if step == "already covered" {
                    assert!(ran.is_none());
                    assert_eq!(row["work"], serde_json::json!([]));
                } else {
                    let mut ran = ran.unwrap();
                    let [(target, done)]: [(usize, bool); 1] =
                        serde_json::from_value(row["work"].clone()).unwrap();
                    let target = target.min(view.state().text().len());
                    assert_eq!(ran.target, target, "{step}");
                    assert!(ran.rounds <= rounds);
                    // Native round quotas and the browser's time slice are
                    // different. Required follow-up wakes keep the same goal.
                    for _ in 0..15 {
                        if !done || ran.published {
                            break;
                        }
                        let next = scheduler.idle_work().unwrap();
                        ran = scheduler
                            .run_idle(&mut view, &next, rounds)
                            .unwrap()
                            .unwrap();
                        assert_eq!(ran.target, target, "{step}");
                        assert!(ran.rounds <= rounds);
                    }
                    assert_eq!(ran.published, done, "{step}");
                }
                assert!(
                    scheduler
                        .run_idle(&mut view, &ticket, rounds)
                        .unwrap()
                        .is_none()
                );
            }
        }
        assert_eq!(view.viewport().interval(), from..to, "{step}");
        assert_eq!(
            view.state().text().len(),
            row["len"].as_u64().unwrap() as usize
        );
        assert_eq!(
            scheduler.idle_work().is_some(),
            row["pending"].as_bool().unwrap(),
            "{step}"
        );
        let syntax = lezer_syntax_utf16(view.state()).unwrap();
        let edit = matches!(step, "accepted edit" | "edit before detach");
        let expected = if edit && !stock { None } else { covered };
        assert_eq!(syntax.as_ref().map(|s| s.parsed_to()), expected, "{step}");
        if let Some(syntax) = syntax {
            assert_eq!(syntax.text(), view.state().text());
            assert_eq!(
                syntax.complete(),
                syntax.parsed_to() == view.state().text().len()
            );
            let end = syntax.tree().root().range().end;
            let browser_end = serde_json::from_value::<usize>(row["treeEnd"].clone()).unwrap();
            if step == "edited visible" {
                // At the same cutoff, Chromium ends at 61036 with mapped
                // fragments and at 49846 when started without those fragments.
                assert_eq!((end, browser_end), (49846, 61036));
            } else {
                assert_eq!(end, browser_end, "{step}");
            }
        }
    }
}

#[test]
fn stock_prefix_uses_the_final_candidate_and_rejects_stale_publications() {
    let slot = Compartment::new();
    let language = lezer_language();
    let rounds = NonZeroUsize::new(2).unwrap();
    let hooks = StateConfig::default().with_candidate_filter(|candidate| {
        let mut plan = candidate.plan().clone();
        if !plan.doc_changed() {
            return Ok(CandidateFilterResult::Keep);
        }
        let draft = lezer_syntax_utf16(candidate.state()?)?.unwrap();
        assert_eq!(draft.text().to_units()[0], 33);
        assert!(plan.effects.is_empty());
        plan.changes = ChangeSet::of(
            plan.changes.desc().length(),
            [Change::new(0..1, Text::from_units(&[64])?)],
        )?;
        Ok(CandidateFilterResult::Replace(plan))
    });
    let doc = fixture_doc();
    let mut view = editor(
        &doc,
        Extension::group([
            slot.of(language.stock_viewport_extension_utf16(rounds)),
            hooks.into(),
        ]),
    );
    let start = view.state().clone();
    let mut worker = LezerUnitViewport::default();
    let stage = |worker: &mut LezerUnitViewport, state: &EditorState| {
        assert_eq!(
            worker
                .ensure(state, 4000, 4096)
                .unwrap()
                .1
                .unwrap()
                .parsed_to(),
            4000
        );
        worker.publication_plan(state).unwrap().unwrap()
    };
    let stale = stage(&mut worker, &start);
    let changes = ChangeSet::of(
        doc.len(),
        [Change::new(0..1, Text::from_units(&[33]).unwrap())],
    )
    .unwrap();
    let update = view
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            ..Default::default()
        }])
        .unwrap();
    // The final edit has equal units but still has a distinct revision.
    assert!(update.doc_changed());
    let prefix = lezer_syntax_utf16(view.state()).unwrap().unwrap();
    assert_eq!(prefix.text(), &doc);
    assert!(prefix.parsed_to() < 3000);
    assert_eq!(
        lezer_syntax_utf16(&start).unwrap().unwrap().parsed_to(),
        3000
    );
    let after_stale = stale.apply(view.state()).unwrap().state;
    assert!(Arc::ptr_eq(
        &prefix,
        &lezer_syntax_utf16(&after_stale).unwrap().unwrap()
    ));

    let stale = stage(&mut worker, view.state());
    let configured = language.configure(None, Some("replacement Lezer"));
    view.dispatch(&[TransactionSpec {
        effects: &[slot.reconfigure(configured.stock_viewport_extension_utf16(rounds))],
        ..Default::default()
    }])
    .unwrap();
    let replacement = lezer_syntax_utf16(view.state()).unwrap().unwrap();
    assert_eq!(replacement.parsed_to(), 3000);
    assert_eq!(replacement.language().name(), "replacement Lezer");
    assert!(std::ptr::eq(
        replacement.tree().root().node_type().unwrap(),
        configured.node_types().find(|node| node.is_top()).unwrap()
    ));
    let after_stale = stale.apply(view.state()).unwrap().state;
    assert!(Arc::ptr_eq(
        &replacement,
        &lezer_syntax_utf16(&after_stale).unwrap().unwrap()
    ));
}

#[test]
fn viewport_first_is_exact_and_requires_more_than_one_thousand_units_left() {
    const SPLIT: usize = 1200;
    for tail in [1000, 1001] {
        let mut content: Vec<_> = "@top Main {}".encode_utf16().collect();
        content.extend([10, 47, 47, 32]);
        content.resize(SPLIT + tail, 120);
        content[SPLIT - 1..=SPLIT].copy_from_slice(&[0xd83d, 0xde00]);
        let mut view = editor(
            &Text::from_units(&content).unwrap(),
            lezer_language().viewport_extension_utf16(),
        );
        interval(&mut view, 0..SPLIT - 1);
        let mut scheduler = LezerUnitScheduler::new(&view).unwrap();
        let ticket = scheduler.idle_work().unwrap();
        scheduler.update(&interval(&mut view, 0..SPLIT)).unwrap();
        // Even a same-unit edit changes the parse revision. Reject this wake
        // until the host supplies the accepted report, then keep it queued.
        let edit = Change::new(0..1, Text::from_units(&content[..1]).unwrap());
        let changes = ChangeSet::of(content.len(), [edit]).unwrap();
        let update = view
            .dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                ..TransactionSpec::default()
            }])
            .unwrap();
        assert!(update.doc_changed());
        assert!(
            scheduler
                .run_idle(&mut view, &ticket, 4096)
                .unwrap()
                .is_none()
        );
        scheduler.update(&update).unwrap();
        assert_eq!(scheduler.idle_work().as_ref(), Some(&ticket));
        assert!(lezer_syntax_utf16(view.state()).unwrap().is_none());
        let ran = scheduler
            .run_idle(&mut view, &ticket, 4096)
            .unwrap()
            .unwrap();
        let syntax = lezer_syntax_utf16(view.state()).unwrap().unwrap();
        assert_eq!(syntax.text().to_units(), content);
        let expected = if tail == 1000 { content.len() } else { SPLIT };
        assert_eq!(ran.target, expected);
        assert_eq!(syntax.parsed_to(), expected);
        assert_eq!(syntax.complete(), tail == 1000);
        assert_eq!(scheduler.idle_work().is_some(), tail == 1001);
        if tail == 1001 {
            assert!(syntax.tree().root().range().end > SPLIT);
        }
    }
}

#[test]
fn rejected_publication_is_retried_without_live_rounds() {
    check_publication_retry(lezer_language().viewport_extension_utf16(), false);
    check_publication_retry(
        lezer_language().stock_viewport_extension_utf16(NonZeroUsize::MIN),
        true,
    );
}

fn check_publication_retry(extension: Extension, stock: bool) {
    let fail = StateField::new(|_| Ok(()), {
        let first = AtomicBool::new(true);
        move |_: &(), _| {
            if first.swap(false, Ordering::Relaxed) {
                Err(ConfigurationError::InvalidFieldData)
            } else {
                Ok(())
            }
        }
    });
    let marker = StateEffectType::new();
    let hooks = StateConfig::default()
        .with_candidate_filter(|candidate| {
            assert!(!candidate.plan().doc_changed());
            assert_eq!(candidate.plan().effects.len(), 1);
            Ok(CandidateFilterResult::Keep)
        })
        .with_transaction_extender({
            let marker = marker.clone();
            move |_, _| TransactionExtension {
                effects: vec![marker.of(())],
                ..Default::default()
            }
        });
    let accepted = Arc::new(AtomicBool::new(false));
    let listener = update_listener({
        let accepted = accepted.clone();
        move |update| {
            assert!(!update.doc_changed());
            assert!(
                lezer_syntax_utf16(update.state())
                    .unwrap()
                    .unwrap()
                    .complete()
            );
            let tr = update.transactions()[0].transaction();
            assert_eq!(
                tr.annotation(Transaction::add_to_history_annotation()),
                None
            );
            assert_eq!(tr.effects.len(), 2);
            assert!(tr.effects[1].get(&marker).is_some());
            accepted.store(true, Ordering::Relaxed);
            Ok(())
        }
    });
    let doc = Text::from_units(
        &"@top Main {} "
            .repeat(300)
            .encode_utf16()
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let mut view = editor(
        &doc,
        Extension::group([extension, hooks.into(), (&fail).into(), listener]),
    );
    let initial = view.state().clone();
    assert_eq!(
        lezer_syntax_utf16(&initial).unwrap().map(|s| s.parsed_to()),
        stock.then_some(3000)
    );
    let mut scheduler = LezerUnitScheduler::new(&view).unwrap();
    let ticket = scheduler.idle_work().unwrap();
    assert!(matches!(
        scheduler.run_idle(&mut view, &ticket, 4096),
        Err(LezerUnitViewportError::State(_))
    ));
    assert!(view.state().same_snapshot(&initial));
    assert!(!accepted.load(Ordering::Relaxed));
    let retry = scheduler.idle_work().unwrap();
    assert_ne!(retry, ticket);
    let ran = scheduler.run_idle(&mut view, &retry, 0).unwrap().unwrap();
    assert_eq!(ran.rounds, 0);
    assert!(ran.published && accepted.load(Ordering::Relaxed));
    assert!(scheduler.idle_work().is_none());
}
