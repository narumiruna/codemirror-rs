use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use codemirror_languages::{
    language::{
        LanguageData,
        lezer::{LANGUAGE_DATA, LanguageFacet},
        yaml::{
            YamlUnitScheduler, YamlUnitSyntax, YamlUnitViewport, YamlUnitViewportError,
            yaml_syntax_utf16,
        },
    },
    language_data::yaml_language,
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, Transaction,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, Compartment, EditorSelection,
        EditorState, Extension, StateConfig, Text, TextInput, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn fixture_doc(name: &str) -> Text {
    let (prefix, tail) = match name {
        "nested" => ("  - [\"", "tail: old"),
        "stream" => ("--- [\"", "..."),
        _ => panic!("unknown fixture {name}"),
    };
    let head = units("root:");
    let tail = units(tail);
    let mut line = units(prefix);
    line.extend([0xd800, 0xd83d, 0xde00, 13]);
    line.extend([120; 76]);
    line.extend(units("\", keep]"));
    let mut lines: Vec<&[u16]> = vec![&line; 2800];
    if name == "nested" {
        lines.insert(0, &head);
    }
    lines.push(&tail);
    Text::from_lines(&lines).unwrap()
}

fn editor(doc: &Text, extension: Extension) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(doc),
            EditorSelection::single(0, 0),
            Extension::group([StateConfig::new(&[124, 124], false).into(), extension]),
        )
        .unwrap(),
    )
}

fn range(value: &Value) -> Range<usize> {
    let [from, to] = serde_json::from_value::<[usize; 2]>(value.clone()).unwrap();
    from..to
}

fn row_viewport(view: &EditorView, row: &Value) -> Viewport {
    let visible = row["visible"].as_array().unwrap().iter().map(range);
    Viewport::new(view.state().text(), range(&row["viewport"]), visible).unwrap()
}

fn syntax(state: &EditorState) -> Option<Arc<YamlUnitSyntax>> {
    yaml_syntax_utf16(state).unwrap()
}

fn coverage(syntax: &YamlUnitSyntax) -> (usize, usize, bool) {
    (
        syntax.parsed_to(),
        syntax.tree().root().range().end,
        syntax.complete(),
    )
}

#[test]
fn pinned_chromium_geometry_prefixes_and_idle_work() {
    for name in ["nested", "stream"] {
        replay(name, false);
        replay(name, true);
    }
}

fn replay(name: &str, timed: bool) {
    let slot = Compartment::new();
    let tick = Arc::new(AtomicU64::new(0));
    let language = if timed {
        let tick = tick.clone();
        let now = AtomicU64::new(0);
        yaml_language().timed_viewport_extension_utf16(move || {
            now.fetch_add(tick.load(Ordering::Relaxed), Ordering::Relaxed)
        })
    } else {
        yaml_language().stock_viewport_extension_utf16(NonZeroUsize::new(2).unwrap())
    };
    let mut view = editor(
        &fixture_doc(name),
        Extension::group([
            slot.of(language),
            StateConfig::default()
                .with_change_filter(|_, _| ChangePermission::Reject)
                .into(),
        ]),
    );
    let mut scheduler = None;
    let mut donors = Vec::new();
    for line in include_str!("fixtures/yaml_unit_schedule.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["name"] != name {
            continue;
        }
        let step = row["step"].as_str().unwrap();
        if step == "mount" {
            view.set_viewport(row_viewport(&view, &row)).unwrap();
            scheduler = Some(YamlUnitScheduler::new(&view).unwrap());
        }
        let scheduler = scheduler.as_mut().unwrap();
        let previous_work = scheduler.idle_work();
        match step {
            "mount" => {}
            "scroll while pending"
            | "scroll within coverage"
            | "back to covered lookahead"
            | "before edit"
            | "scroll beyond coverage" => {
                let geometry = row_viewport(&view, &row);
                scheduler
                    .update(&view.set_viewport(geometry).unwrap().unwrap())
                    .unwrap();
                if step == "scroll while pending" {
                    assert_eq!(scheduler.idle_work(), previous_work);
                }
            }
            "accepted selection" => {
                let update = view
                    .dispatch(&[TransactionSpec {
                        selection: Some(&EditorSelection::single(1, 1)),
                        ..Default::default()
                    }])
                    .unwrap();
                scheduler.update(&update).unwrap();
            }
            "accepted edit" | "edit before detach" => {
                let old = syntax(view.state()).unwrap();
                let change = if step == "accepted edit" {
                    let insert: Vec<u16> = serde_json::from_value(row["insert"].clone()).unwrap();
                    let (&lf, line) = insert.split_last().unwrap();
                    assert_eq!(lf, 10);
                    Change::new(0..0, Text::from_lines(&[line, &[]]).unwrap())
                } else {
                    Change::new(2..3, Text::from_units(&[65]).unwrap())
                };
                let changes = ChangeSet::of(view.state().text().len(), [change]).unwrap();
                let spec = TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&changes)),
                    ..Default::default()
                };
                let rejected = view.dispatch(&[spec]).unwrap();
                assert!(!rejected.doc_changed());
                assert!(Arc::ptr_eq(&old, &syntax(rejected.state()).unwrap()));
                scheduler.update(&rejected).unwrap();
                assert_eq!(scheduler.idle_work(), previous_work);
                tick.store(21, Ordering::Relaxed);
                let accepted = view
                    .dispatch(&[TransactionSpec {
                        unfiltered: true,
                        ..spec
                    }])
                    .unwrap();
                tick.store(0, Ordering::Relaxed);
                assert!(accepted.doc_changed());
                let [edit] = accepted.transactions() else {
                    panic!("one accepted edit")
                };
                assert!(edit.transaction().effects.is_empty());
                scheduler.update(&accepted).unwrap();
            }
            "detach" => {
                let update = view
                    .dispatch(&[TransactionSpec {
                        effects: &[slot.reconfigure(Extension::default())],
                        ..Default::default()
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
                    assert_eq!(row["work"], json!([]));
                } else {
                    let [(target, done)]: [(usize, bool); 1] =
                        serde_json::from_value(row["work"].clone()).unwrap();
                    let target = target.min(view.state().text().len());
                    let mut ran = ran.unwrap();
                    let mut used = ran.rounds;
                    for _ in 0..64 {
                        assert_eq!(ran.target, target, "{step}");
                        assert!(ran.rounds <= rounds);
                        if ran.published || !done {
                            break;
                        }
                        let next = scheduler.idle_work().unwrap();
                        ran = scheduler
                            .run_idle(&mut view, &next, rounds)
                            .unwrap()
                            .unwrap();
                        used += ran.rounds;
                    }
                    if timed && step == "edited visible" {
                        assert_eq!(json!(used), row["stop"]["mapped"]["advances"], "{name}");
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
        // Use Chromium geometry for layout reports and the native view's
        // own geometry mapping after edits.
        assert_eq!(view.viewport(), &row_viewport(&view, &row), "{step}");
        let len: usize = serde_json::from_value(row["len"].clone()).unwrap();
        assert_eq!(view.state().text().len(), len, "{step}");
        assert_eq!(
            scheduler.idle_work().is_some(),
            row["pending"].as_bool().unwrap(),
            "{step}"
        );
        let published = syntax(view.state());
        if timed && matches!(step, "before edit" | "accepted edit") {
            donors.push(published.as_ref().unwrap().clone());
        }
        if timed && step == "edited visible" {
            let tree = published.as_ref().unwrap().tree().raw();
            let shared = tree
                .wast_objects()
                .filter(|n| {
                    n.term().is_some()
                        && donors
                            .iter()
                            .any(|d| d.tree().raw().wast_objects().any(|old| n.same_object(&old)))
                })
                .count();
            assert_eq!(json!(shared), row["stop"]["mapped"]["shared"], "{name}");
        }
        let to: Option<usize> = serde_json::from_value(row["covered"].clone()).unwrap();
        let end: usize = serde_json::from_value(row["treeEnd"].clone()).unwrap();
        let mut expected = to.map(|to| (to, end, to == len));
        match (name, step) {
            ("nested", "accepted edit" | "edit before detach") if !timed => {
                // The browser stops at the next token position. The round
                // quota uses the last position strictly behind the frontier.
                assert_eq!(expected, Some((8, 15, false)));
                expected = Some((14, 15, false));
            }
            (_, "edited visible") => {
                let cold = &row["stop"]["cold"];
                let mapped = &row["stop"]["mapped"];
                assert_eq!(mapped["end"], end);
                assert_eq!(cold["shared"], 0);
                if name == "stream" {
                    // The browser reused mapped Tree objects and crossed
                    // the cutoff farther. Only the round adapter is cold.
                    assert!(mapped["shared"].as_u64().unwrap() > 0);
                    assert!(mapped["advances"].as_u64() < cold["advances"].as_u64());
                    let cold_end = serde_json::from_value::<usize>(cold["end"].clone()).unwrap();
                    assert!(cold_end < end);
                    if !timed {
                        expected.as_mut().unwrap().1 = cold_end;
                    }
                } else {
                    assert_eq!(cold, mapped);
                }
            }
            _ => {}
        }
        assert_eq!(
            published.as_deref().map(coverage),
            expected,
            "{name} {step}"
        );
        if let Some(published) = published {
            assert_eq!(published.text(), view.state().text());
        }
    }
}

#[test]
fn quota_is_not_a_clock_but_fixed_stops_agree() {
    let doc = fixture_doc("nested");
    let line = [35, 32, 97, 100, 100, 101, 100, 32, 0xd801, 13];
    let change = Change::new(0..0, Text::from_lines(&[&line, &[]]).unwrap());
    let changes = ChangeSet::of(doc.len(), [change]).unwrap();
    for (quota, expected) in [
        (1, (7, 8, false)),
        (2, (14, 15, false)),
        (3, (15, 16, false)),
    ] {
        let view = editor(
            &doc,
            yaml_language().stock_viewport_extension_utf16(NonZeroUsize::new(quota).unwrap()),
        );
        let state = view.state().update(&changes, None).unwrap().state;
        assert_eq!(coverage(&syntax(&state).unwrap()), expected);
    }
    // Chromium took the same edit at 21 and 11 ms per clock read. Ask a
    // cold native job for those exact two cutoffs, independent of the quota.
    let edited = editor(
        &changes.apply(&doc).unwrap(),
        yaml_language().viewport_extension_utf16(),
    );
    for (target, end) in [(8, 15), (15, 16)] {
        let (_, ready) = YamlUnitViewport::default()
            .ensure(edited.state(), target, 64)
            .unwrap();
        assert_eq!(coverage(&ready.unwrap()), (target, end, false));
    }
}

#[test]
fn an_unread_tail_edit_can_keep_private_live_work() {
    let doc = fixture_doc("nested");
    let view = editor(
        &doc,
        yaml_language().stock_viewport_extension_utf16(NonZeroUsize::new(2).unwrap()),
    );
    let mut worker = YamlUnitViewport::default();
    let (prefix_rounds, ready) = worker.ensure(view.state(), 5000, 4096).unwrap();
    assert!(prefix_rounds > 0);
    assert_eq!(ready.unwrap().parsed_to(), 5000);
    let stale = worker.publication_plan(view.state()).unwrap().unwrap();
    let changes = ChangeSet::of(
        doc.len(),
        [Change::new(
            doc.len() - 3..doc.len(),
            Text::from_units(&[0xd801, 0xd83d, 0xde00]).unwrap(),
        )],
    )
    .unwrap();
    let edited = view.state().update(&changes, None).unwrap().state;
    assert!(syntax(&edited).unwrap().parsed_to() < 5000);
    assert!(worker.publication_plan(&edited).unwrap().is_none());
    let (resumed, ready) = worker.ensure(&edited, 7000, 4096).unwrap();
    let (cold, expected) = YamlUnitViewport::default()
        .ensure(&edited, 7000, 4096)
        .unwrap();
    assert_eq!(cold, prefix_rounds + resumed);
    let ready = ready.unwrap();
    assert_eq!(coverage(&ready), coverage(&expected.unwrap()));
    assert_eq!(ready.text(), edited.text());
    assert!(
        syntax(&stale.apply(&edited).unwrap().state)
            .unwrap()
            .parsed_to()
            < 5000
    );
}

#[test]
fn a_rewritten_candidate_owns_its_prefix_and_invalidates_older_stages() {
    let language = yaml_language();
    let slot = Compartment::new();
    let quota = NonZeroUsize::new(2).unwrap();
    let config = StateConfig::default().with_candidate_filter(|candidate| {
        let mut plan = candidate.plan().clone();
        if !plan.doc_changed() {
            return Ok(CandidateFilterResult::Keep);
        }
        let draft = syntax(candidate.state()?).unwrap();
        assert_eq!(
            draft.text().line(1).unwrap().text.to_units(),
            units("# added")
        );
        assert!(plan.effects.is_empty());
        // The replacement writes the same unit as the original text. It
        // must still materialize a new revision, not reuse the draft tree.
        plan.changes = ChangeSet::of(
            plan.changes.desc().length(),
            [Change::new(0..1, Text::from_units(&[114])?)],
        )?;
        Ok(CandidateFilterResult::Replace(plan))
    });
    let doc = fixture_doc("nested");
    let mut view = editor(
        &doc,
        Extension::group([
            slot.of(language.stock_viewport_extension_utf16(quota)),
            config.into(),
        ]),
    );
    let start = view.state().clone();
    let mut worker = YamlUnitViewport::default();
    let stage = |worker: &mut YamlUnitViewport, state: &EditorState| {
        assert!(worker.ensure(state, 4000, 4096).unwrap().1.is_some());
        worker.publication_plan(state).unwrap().unwrap()
    };
    let stale = stage(&mut worker, &start);
    let draft = TransactionPlan::new(
        ChangeSet::of(
            doc.len(),
            [Change::new(
                0..0,
                Text::from_lines(&[&units("# added"), &[]]).unwrap(),
            )],
        )
        .unwrap(),
    );
    let mapped = start
        .resolve_transaction(&[stale.as_spec(), draft.as_spec()])
        .unwrap();
    assert!(mapped.effects.is_empty());
    let accepted = view.dispatch(&[draft.as_spec()]).unwrap();
    assert!(accepted.doc_changed());
    let prefix = syntax(view.state()).unwrap();
    assert_eq!(prefix.text(), &doc);
    assert!(prefix.parsed_to() < 3000);
    assert_eq!(coverage(&syntax(&start).unwrap()), (3000, 3038, false));
    assert!(worker.publication_plan(view.state()).unwrap().is_none());
    assert!(Arc::ptr_eq(
        &prefix,
        &syntax(&stale.apply(view.state()).unwrap().state).unwrap()
    ));

    let stale = stage(&mut worker, view.state());
    let facet = LanguageFacet::new(None);
    let configured = language.with_node_props(&[LANGUAGE_DATA.add({
        let facet = facet.clone();
        move |row| row.is_top().then(|| Some(facet.clone()))
    })]);
    let update = view
        .dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(Extension::group([
                configured.stock_viewport_extension_utf16(quota),
                facet.of_utf16(LanguageData::default().with("probe", "custom")),
            ]))],
            ..Default::default()
        }])
        .unwrap();
    let replacement = syntax(update.state()).unwrap();
    assert!(replacement.language() == &configured);
    assert_eq!(coverage(&replacement), (3000, 3038, false));
    assert_eq!(
        update
            .state()
            .language_data_at::<&str>("probe", 2, Assoc::After)
            .unwrap(),
        vec!["custom"]
    );
    assert!(Arc::ptr_eq(
        &replacement,
        &syntax(&stale.apply(view.state()).unwrap().state).unwrap()
    ));
}

#[test]
fn split_surrogate_coverage_survives_a_filtered_idle_publication() {
    let mut line = units("key: \"");
    line.resize(2999, 120);
    line.extend([0xd83d, 0xde00, 0xd800, 13, 34]);
    let mut tail = units("tail: ");
    tail.extend([120; 1200]);
    let doc = Text::from_lines(&[&line, &tail]).unwrap();
    let reject = Arc::new(AtomicBool::new(true));
    let config = StateConfig::default().with_candidate_filter({
        let reject = reject.clone();
        move |candidate| {
            let mut plan = candidate.plan().clone();
            if plan.effects.is_empty() {
                return Ok(CandidateFilterResult::Keep);
            }
            assert_eq!(plan.effects.len(), 1);
            assert!(!plan.doc_changed());
            assert_eq!(
                plan.annotation(Transaction::add_to_history_annotation()),
                None
            );
            assert_eq!(syntax(candidate.state()?).unwrap().parsed_to(), 3001);
            if reject.load(Ordering::Relaxed) {
                plan.effects.clear();
                Ok(CandidateFilterResult::Replace(plan))
            } else {
                Ok(CandidateFilterResult::Keep)
            }
        }
    });
    let mut view = editor(
        &doc,
        Extension::group([
            yaml_language().stock_viewport_extension_utf16(NonZeroUsize::MIN),
            config.into(),
        ]),
    );
    let initial = syntax(view.state()).unwrap();
    assert_eq!(initial.parsed_to(), 3000);
    assert!(initial.tree().root().range().end >= line.len());
    assert_eq!(initial.text().to_lines(), vec![line, tail]);
    assert_eq!(view.state().line_break(), &[124, 124]);
    let worker = YamlUnitViewport::default();
    assert!(worker.available(view.state(), 3000).unwrap());
    assert!(!worker.available(view.state(), 3001).unwrap());

    let mut scheduler = YamlUnitScheduler::new(&view).unwrap();
    let report = view
        .set_viewport(Viewport::new(&doc, 0..3001, []).unwrap())
        .unwrap()
        .unwrap();
    scheduler.update(&report).unwrap();
    let blocked = scheduler
        .run_idle(&mut view, &scheduler.idle_work().unwrap(), 32)
        .unwrap()
        .unwrap();
    assert_eq!(blocked.target, 3001);
    assert!(!blocked.published);
    assert!(Arc::ptr_eq(&initial, &syntax(view.state()).unwrap()));
    assert!(scheduler.idle_work().is_none());

    reject.store(false, Ordering::Relaxed);
    let selection = EditorSelection::single(3001, 3001);
    let update = view
        .dispatch(&[TransactionSpec {
            selection: Some(&selection),
            ..Default::default()
        }])
        .unwrap();
    scheduler.update(&update).unwrap();
    let adopted = scheduler
        .run_idle(&mut view, &scheduler.idle_work().unwrap(), 0)
        .unwrap()
        .unwrap();
    assert_eq!(
        (adopted.target, adopted.rounds, adopted.published),
        (3001, 0, true)
    );
    let published = syntax(view.state()).unwrap();
    assert_eq!(published.parsed_to(), 3001);
    assert_eq!(published.text(), &doc);
}

#[test]
fn strict_stock_reports_an_error_beyond_the_edit_quota_in_idle() {
    let strict = yaml_language().configure(Some(true), None);
    let extension = strict.stock_viewport_extension_utf16(NonZeroUsize::MIN);
    let valid = Text::from_units(&units("key: [ok]")).unwrap();
    let invalid = Text::from_units(&units("key: [@]")).unwrap();
    let error = strict.parse_utf16(&invalid.to_units()).unwrap_err();
    assert!(matches!(
        EditorState::new_with_extensions(TextInput::Text(&invalid), EditorSelection::single(0, 0), strict.utf16_extension()),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(e))) if e == error,
    ));
    let mut view = editor(&valid, extension);
    let previous = view.state().clone();
    assert_eq!(
        coverage(&syntax(&previous).unwrap()),
        (valid.len(), valid.len(), true)
    );
    let mut scheduler = YamlUnitScheduler::new(&view).unwrap();
    assert!(scheduler.idle_work().is_none());
    let change = Change::new(6..8, Text::from_units(&[64]).unwrap());
    let changes = ChangeSet::of(valid.len(), [change]).unwrap();
    let update = view
        .dispatch(&[TransactionPlan::new(changes).as_spec()])
        .unwrap();
    assert!(update.doc_changed());
    assert_eq!(view.state().text(), &invalid);
    assert!(!syntax(view.state()).is_some_and(|tree| tree.complete()));
    scheduler.update(&update).unwrap();
    assert_eq!(
        scheduler.run_idle(&mut view, &scheduler.idle_work().unwrap(), 64),
        Err(YamlUnitViewportError::Parse(error))
    );
    assert!(view.state().same_snapshot(update.state()));
    let repair = Change::new(6..7, Text::from_units(&units("ok")).unwrap());
    let changes = ChangeSet::of(invalid.len(), [repair]).unwrap();
    let update = view
        .dispatch(&[TransactionPlan::new(changes).as_spec()])
        .unwrap();
    scheduler.update(&update).unwrap();
    let work = scheduler.idle_work().unwrap();
    assert!(
        scheduler
            .run_idle(&mut view, &work, 64)
            .unwrap()
            .unwrap()
            .published
    );
    assert_eq!(view.state().text(), &valid);
    assert_eq!(
        coverage(&syntax(view.state()).unwrap()),
        (valid.len(), valid.len(), true)
    );
    assert_eq!(syntax(&previous).unwrap().text(), &valid);
}
