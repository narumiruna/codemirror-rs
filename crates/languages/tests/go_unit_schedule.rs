use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use codemirror_languages::{
    language::{
        LanguageData,
        go::{GoUnitScheduler, GoUnitSyntax, GoUnitViewport, GoUnitViewportError, go_syntax_utf16},
        lezer::{LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError},
    },
    language_data::go_language,
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, Transaction,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, Compartment, EditorSelection, EditorState,
        Extension, StateConfig, Text, TextInput, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/go_unit_schedule.jsonl");
const EDIT_ROUNDS: NonZeroUsize = NonZeroUsize::new(2).unwrap();

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn stock_doc() -> Text {
    let head = units("package p");
    let mut line = units("var raw = \"");
    line.extend([0xd800, 0xd83d, 0xde00, 13]);
    line.extend([120; 76]);
    line.push(34);
    let tail = units("var tail = 1");
    let mut lines: Vec<&[u16]> = vec![&line; 2800];
    lines.insert(0, &head);
    lines.extend([tail.as_slice(), &[]]);
    Text::from_lines(&lines).unwrap()
}

fn configured_doc() -> Text {
    let head = units("package p");
    let mut line = units("var raw = `");
    line.resize(2999 - head.len() - 1, 120);
    line.extend([0xd83d, 0xde00, 0xd800, 13, 96]);
    let tail = units(&format!("var tail = \"{}\"", "y".repeat(1200)));
    Text::from_lines(&[&head, &line, &tail, &[]]).unwrap()
}

fn editor(doc: &Text, extension: Extension) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(doc),
            EditorSelection::single(0, 0),
            Extension::group([StateConfig::new(&[58, 58], false).into(), extension]),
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

fn syntax(state: &EditorState) -> Option<Arc<GoUnitSyntax>> {
    go_syntax_utf16(state).unwrap()
}

fn coverage(syntax: &GoUnitSyntax) -> (usize, usize, bool) {
    (
        syntax.parsed_to(),
        syntax.tree().root().range().end,
        syntax.complete(),
    )
}

fn rows() -> impl Iterator<Item = Value> {
    FIXTURE
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn row_for(step: &str) -> Value {
    rows().find(|row| row["step"] == step).unwrap()
}

fn edit_from_row(row: &Value, len: usize) -> ChangeSet {
    let insert: Vec<u16> = serde_json::from_value(row["insert"].clone()).unwrap();
    let (&lf, line) = insert.split_last().unwrap();
    assert_eq!(lf, 10);
    ChangeSet::of(
        len,
        [Change::new(0..0, Text::from_lines(&[line, &[]]).unwrap())],
    )
    .unwrap()
}

#[test]
fn pinned_chromium_geometry_prefixes_and_idle_work() {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    let tick = Arc::new(AtomicU64::new(0));
    let clock_tick = tick.clone();
    let now = AtomicU64::new(0);
    let slot = Compartment::new();
    let mut view = editor(
        &stock_doc(),
        slot.of(go_language().timed_viewport_extension_utf16(move || {
            let step = clock_tick.load(Relaxed);
            now.fetch_add(step, Relaxed) + step
        })),
    );
    view.set_viewport(row_viewport(&view, &row_for("mount")))
        .unwrap();
    let mut scheduler = GoUnitScheduler::new(&view).unwrap();
    let mut donor: Option<Arc<GoUnitSyntax>> = None;
    for row in rows() {
        let step = row["step"].as_str().unwrap();
        if step.starts_with("configured ") {
            continue;
        }
        let previous = scheduler.idle_work();
        tick.store(
            if matches!(step, "accepted edit" | "edit before detach") {
                21
            } else {
                0
            },
            Relaxed,
        );
        match step {
            "mount" => assert_eq!(row["work"], json!([["state", 3000, true]])),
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
                    assert_eq!(scheduler.idle_work(), previous);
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
                let len = view.state().text().len();
                let changes = if step == "accepted edit" {
                    edit_from_row(&row, len)
                } else {
                    ChangeSet::of(len, [Change::new(3..4, Text::from_units(&[65]).unwrap())])
                        .unwrap()
                };
                let update = view
                    .dispatch(&[TransactionSpec {
                        changes: Some(TransactionChanges::Prepared(&changes)),
                        ..Default::default()
                    }])
                    .unwrap();
                let [edit] = update.transactions() else {
                    panic!("one accepted edit")
                };
                assert!(update.doc_changed());
                assert!(edit.transaction().effects.is_empty());
                assert_eq!(row["transactions"], json!([[true, 0, false, null]]));
                scheduler.update(&update).unwrap();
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
                        .run_idle(&mut view, &previous.unwrap(), 4096)
                        .unwrap()
                        .is_none()
                );
            }
            _ => {
                let ticket = previous.unwrap();
                let quota = if step == "interrupted" { 1 } else { 4096 };
                let ran = scheduler.run_idle(&mut view, &ticket, quota).unwrap();
                if step == "already covered" {
                    assert!(ran.is_none());
                    assert_eq!(row["work"], json!([]));
                } else {
                    let [(kind, target, done)]: [(String, usize, bool); 1] =
                        serde_json::from_value(row["work"].clone()).unwrap();
                    assert_eq!(kind, "idle");
                    let target = target.min(view.state().text().len());
                    let mut ran = ran.unwrap();
                    for _ in 0..64 {
                        assert_eq!(ran.target, target, "{step}");
                        assert!(ran.rounds <= quota);
                        if ran.published || !done {
                            break;
                        }
                        let next = scheduler.idle_work().unwrap();
                        ran = scheduler
                            .run_idle(&mut view, &next, quota)
                            .unwrap()
                            .unwrap();
                    }
                    assert_eq!(ran.published, done, "{step}");
                    if step == "edited visible" {
                        // The timed context counts the final stopAt closure as an advance.
                        assert_eq!(json!(ran.rounds), row["stop"]["mapped"]["advances"]);
                    }
                    assert_eq!(
                        row["transactions"],
                        if done {
                            json!([[false, 1, true, null]])
                        } else {
                            json!([])
                        }
                    );
                }
                assert!(
                    scheduler
                        .run_idle(&mut view, &ticket, quota)
                        .unwrap()
                        .is_none()
                );
            }
        }
        // Supply browser layout reports. The rest must follow view geometry
        // mapping, including the edit while the viewport is far from it.
        assert_eq!(view.viewport(), &row_viewport(&view, &row), "{step}");
        let len = view.state().text().len();
        assert_eq!(json!(len), row["len"], "{step}");
        assert_eq!(
            json!(scheduler.idle_work().is_some()),
            row["pending"],
            "{step}"
        );
        let published = syntax(view.state());
        if step == "before edit" {
            donor.clone_from(&published);
        }
        let to: Option<usize> = serde_json::from_value(row["covered"].clone()).unwrap();
        let end: usize = serde_json::from_value(row["treeEnd"].clone()).unwrap();
        let expected = to.map(|to| (to, end, to == len));
        if step == "edited visible" {
            let cold = &row["stop"]["cold"];
            let mapped = &row["stop"]["mapped"];
            assert_eq!(cold["shared"], 0);
            assert_eq!(mapped["end"], end);
            assert!(mapped["shared"].as_u64().unwrap() > 0);
            assert!(mapped["advances"].as_u64().unwrap() < cold["advances"].as_u64().unwrap());
            let cold_end = serde_json::from_value::<usize>(cold["end"].clone()).unwrap();
            assert!(cold_end < end);
            let old = donor.as_ref().unwrap().tree().raw();
            let shared = published
                .as_ref()
                .unwrap()
                .tree()
                .raw()
                .wast_objects()
                .filter(|o| o.term().is_some() && old.wast_objects().any(|p| o.same_object(&p)))
                .count();
            assert_eq!(json!(shared), mapped["shared"]);
        }
        assert_eq!(published.as_deref().map(coverage), expected, "{step}");
        if let Some(published) = published {
            assert_eq!(published.text(), view.state().text());
        }
    }
}

#[test]
fn the_edit_quota_is_not_a_browser_clock() {
    let doc = stock_doc();
    let row = row_for("accepted edit");
    assert_eq!(row["work"], json!([["state", 128386, false]]));
    assert_eq!(row["stop"]["cold"]["end"], 10);
    let changes = edit_from_row(&row, doc.len());
    for (quota, expected) in [
        (1, (8, 9, false)),
        (2, (9, 10, false)),
        (3, (11, 12, false)),
    ] {
        let view = editor(
            &doc,
            go_language().stock_viewport_extension_utf16(NonZeroUsize::new(quota).unwrap()),
        );
        let edited = view.state().update(&changes, None).unwrap().state;
        assert_eq!(
            coverage(&syntax(&edited).unwrap()),
            expected,
            "quota {quota}"
        );
    }
    // The same Chromium edit with 21 and 11 ms per clock read ended at
    // different cutoffs. Cold native fixed stops do not use either clock.
    let edited = editor(
        &changes.apply(&doc).unwrap(),
        go_language().viewport_extension_utf16(),
    );
    for (target, end) in [(9, 10), (10, 12)] {
        let (_, ready) = GoUnitViewport::default()
            .ensure(edited.state(), target, 64)
            .unwrap();
        assert_eq!(coverage(&ready.unwrap()), (target, end, false));
    }
}

#[test]
fn configured_prefixes_follow_the_accepted_rewrite_not_the_draft() {
    let doc = configured_doc();
    let slot = Compartment::new();
    let marker = NodeProp::new();
    let facet = LanguageFacet::new(None);
    let configured = go_language()
        .configure(None, Some("configured-go"))
        .with_node_props(&[
            marker.add(|row| row.is_top().then_some(42)),
            LANGUAGE_DATA.add({
                let facet = facet.clone();
                move |row| row.is_top().then(|| Some(facet.clone()))
            }),
        ]);
    let config = StateConfig::default().with_candidate_filter(|candidate| {
        let mut plan = candidate.plan().clone();
        if !plan.doc_changed() {
            return Ok(CandidateFilterResult::Keep);
        }
        let draft = syntax(candidate.state()?).unwrap();
        assert_eq!(
            draft.text().line(1).unwrap().text.to_units(),
            units("package draft")
        );
        assert!(plan.effects.is_empty());
        // The original unit is restored, but this is still an edit.
        plan.changes = ChangeSet::of(
            plan.changes.desc().length(),
            [Change::new(8..9, Text::from_units(&[112])?)],
        )?;
        Ok(CandidateFilterResult::Replace(plan))
    });
    let mut view = editor(
        &doc,
        Extension::group([
            slot.of(configured.stock_viewport_extension_utf16(EDIT_ROUNDS)),
            facet.of_utf16(LanguageData::default().with("probe", "configured")),
            config.into(),
        ]),
    );
    let start = view.state().clone();
    let mut worker = GoUnitViewport::default();
    let stage = |worker: &mut GoUnitViewport, state: &EditorState| {
        assert!(worker.ensure(state, 3200, 4096).unwrap().1.is_some());
        worker.publication_plan(state).unwrap().unwrap()
    };
    let stale = stage(&mut worker, &start);
    let draft = TransactionPlan::new(
        ChangeSet::of(
            doc.len(),
            [Change::new(
                8..9,
                Text::from_units(&units("draft")).unwrap(),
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
    assert_eq!(accepted.state().text(), &doc);
    assert!(worker.publication_plan(view.state()).unwrap().is_none());
    let edited = syntax(view.state()).unwrap();
    assert!(Arc::ptr_eq(
        &edited,
        &syntax(&stale.apply(view.state()).unwrap().state).unwrap()
    ));
    for (step, state) in [
        ("configured mount", &start),
        ("configured rewrite", view.state()),
    ] {
        let row = row_for(step);
        let syntax = syntax(state).unwrap();
        assert_eq!(json!(syntax.parsed_to()), row["covered"], "{step}");
        let root = syntax.tree().root();
        assert_eq!(json!(root.range().end), row["treeEnd"], "{step}");
        assert_eq!(json!(root.name()), row["top"]);
        assert_eq!(json!(root.prop(&marker)), row["marker"]);
        let vars: Vec<_> = root
            .children()
            .filter(|node| node.name() == "VarDecl")
            .map(|node| [node.range().start, node.range().end])
            .collect();
        assert_eq!(json!(vars), row["children"]);
        assert!(syntax.language() == &configured);
        assert_eq!(
            state
                .language_data_at::<&str>("probe", 2, Assoc::After)
                .unwrap(),
            ["configured"]
        );
    }
    assert_eq!(
        &start.text().to_units()[2999..3004],
        &[0xd83d, 0xde00, 0xd800, 13, 96]
    );
    assert_eq!(start.line_break(), &[58, 58]);
    let mut cold = GoUnitViewport::default();
    assert!(cold.available(&start, 3000).unwrap());
    assert!(!cold.available(&start, 3001).unwrap());
    let stale = stage(&mut cold, view.state());
    let update = view
        .dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(go_language().stock_viewport_extension_utf16(EDIT_ROUNDS))],
            ..Default::default()
        }])
        .unwrap();
    let replacement = syntax(update.state()).unwrap();
    assert!(replacement.language() == go_language());
    assert_eq!(replacement.parsed_to(), 3000);
    assert!(Arc::ptr_eq(
        &replacement,
        &syntax(&stale.apply(view.state()).unwrap().state).unwrap()
    ));
}

#[test]
fn normal_idle_effects_retry_without_rounds_and_use_the_viewport_interval() {
    let doc = configured_doc();
    let len = doc.len();
    let filter_effect = Arc::new(AtomicBool::new(true));
    let config = StateConfig::default().with_candidate_filter({
        let filter_effect = filter_effect.clone();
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
            let stage = syntax(candidate.state()?).unwrap();
            if filter_effect.load(Ordering::Relaxed) {
                assert_eq!(stage.parsed_to(), len - 1001);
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
            go_language().stock_viewport_extension_utf16(EDIT_ROUNDS),
            config.into(),
        ]),
    );
    let mut scheduler = GoUnitScheduler::new(&view).unwrap();
    let initial = syntax(view.state()).unwrap();
    let end = len - 1001;
    let viewport = Viewport::new(&doc, 0..end, [0..10, 11..20]).unwrap();
    scheduler
        .update(&view.set_viewport(viewport).unwrap().unwrap())
        .unwrap();
    let blocked = scheduler
        .run_idle(&mut view, &scheduler.idle_work().unwrap(), 64)
        .unwrap()
        .unwrap();
    assert_eq!(blocked.target, end);
    assert!(!blocked.published);
    assert!(scheduler.idle_work().is_none());
    assert!(Arc::ptr_eq(&initial, &syntax(view.state()).unwrap()));

    filter_effect.store(false, Ordering::Relaxed);
    let update = view
        .dispatch(&[TransactionSpec {
            selection: Some(&EditorSelection::single(1, 1)),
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
        (end, 0, true)
    );
    assert!(!syntax(view.state()).unwrap().complete());

    let viewport = Viewport::new(&doc, 0..end + 1, []).unwrap();
    scheduler
        .update(&view.set_viewport(viewport).unwrap().unwrap())
        .unwrap();
    let eof = scheduler
        .run_idle(&mut view, &scheduler.idle_work().unwrap(), 64)
        .unwrap()
        .unwrap();
    assert_eq!(eof.target, len);
    assert!(eof.published);
    assert_eq!(coverage(&syntax(view.state()).unwrap()), (len, len, true));
    assert!(scheduler.idle_work().is_none());
}

#[test]
fn strict_stock_edit_accepts_a_failed_stage_and_reports_an_unread_error_in_idle() {
    let strict = go_language().configure(Some(true), None);
    let stock = strict.stock_viewport_extension_utf16(NonZeroUsize::MIN);
    let doc = Text::from_lines(&[&units("package p"), &units("var x = 1"), &[]]).unwrap();
    let pos = doc.len();
    let bad = ChangeSet::of(
        pos,
        [Change::new(pos..pos, Text::from_units(&[41]).unwrap())],
    )
    .unwrap();
    let bad_doc = bad.apply(&doc).unwrap();
    let error = strict.parse_utf16(&bad_doc.to_units()).unwrap_err();
    let mut job = strict.parse_job_utf16(bad_doc.to_units());
    // The edit's one round reads `package`, but not its required name.
    // Forcing this reached prefix closed fails without ending the job.
    assert!(matches!(
        job.advance(6, 1),
        Err(ParseError::UnexpectedToken { offset: 7, .. })
    ));
    assert_eq!(job.advance(pos + 1, 64).unwrap_err(), error);
    let sync = editor(&doc, strict.utf16_extension());
    assert!(matches!(sync.state().update(&bad, None),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(e))) if e == error));

    let mut view = editor(&doc, stock);
    assert!(syntax(view.state()).unwrap().complete());
    let mut scheduler = GoUnitScheduler::new(&view).unwrap();
    assert!(scheduler.idle_work().is_none());
    let update = view
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&bad)),
            ..Default::default()
        }])
        .unwrap();
    assert_eq!(update.state().text(), &bad_doc);
    assert!(syntax(update.state()).is_none());
    scheduler.update(&update).unwrap();
    let work = scheduler.idle_work().unwrap();
    assert_eq!(
        scheduler.run_idle(&mut view, &work, 64),
        Err(GoUnitViewportError::Parse(error))
    );
    assert!(view.state().same_snapshot(update.state()));
    assert!(scheduler.idle_work().is_none());
    let repair = ChangeSet::of(pos + 1, [Change::new(pos..pos + 1, Text::default())]).unwrap();
    let update = view
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&repair)),
            ..Default::default()
        }])
        .unwrap();
    scheduler.update(&update).unwrap();
    assert_eq!(view.state().text(), &doc);
    assert!(syntax(view.state()).is_none());
    let work = scheduler.idle_work().unwrap();
    assert!(
        scheduler
            .run_idle(&mut view, &work, 64)
            .unwrap()
            .unwrap()
            .published
    );
    assert!(syntax(view.state()).unwrap().complete());
    assert!(scheduler.idle_work().is_none());
}
