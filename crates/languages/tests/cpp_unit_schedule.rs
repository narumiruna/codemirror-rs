use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use codemirror_languages::{
    language::{
        LanguageData,
        cpp::{
            CppUnitScheduler, CppUnitSyntax, CppUnitViewport, CppUnitViewportError,
            cpp_syntax_utf16,
        },
        lezer::{LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError},
    },
    language_data::cpp_language,
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, Transaction,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, Compartment, EditorSelection, EditorState,
        Extension, StateConfig, Text, TextInput, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, ViewUpdate, Viewport, update_listener};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/cpp_unit_schedule.jsonl");
const EDIT_ROUNDS: NonZeroUsize = NonZeroUsize::new(2).unwrap();

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn stock_doc() -> Text {
    let head = units("int p;");
    let mut line = units("const char *s = R\"tag(");
    line.extend([0xd800, 0xd83d, 0xde00, 13]);
    line.extend([120; 68]);
    line.extend(units(")tag\";"));
    let tail = units("int tail = 1;");
    let mut lines: Vec<&[u16]> = vec![&line; 2800];
    lines.insert(0, &head);
    lines.extend([tail.as_slice(), &[]]);
    Text::from_lines(&lines).unwrap()
}

fn configured_doc() -> Text {
    let head = units("int p;");
    let mut line = units("const char *raw = R\"tag(");
    line.resize(2999 - head.len() - 1, 120);
    line.extend([0xd83d, 0xde00, 0xd800, 13]);
    line.extend(units(")tag\";"));
    let tail = units(&format!("const char *tail = \"{}\";", "y".repeat(1200)));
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

fn change(len: usize, from: Range<usize>, insert: &str) -> ChangeSet {
    ChangeSet::of(
        len,
        [Change::new(from, Text::from_units(&units(insert)).unwrap())],
    )
    .unwrap()
}

fn dispatch_changes(view: &mut EditorView, changes: &ChangeSet) -> ViewUpdate {
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(changes)),
        ..Default::default()
    }])
    .unwrap()
}

fn select(view: &mut EditorView) -> ViewUpdate {
    view.dispatch(&[TransactionSpec {
        selection: Some(&EditorSelection::single(1, 1)),
        ..Default::default()
    }])
    .unwrap()
}

fn range(value: &Value) -> Range<usize> {
    let [from, to] = serde_json::from_value::<[usize; 2]>(value.clone()).unwrap();
    from..to
}

fn row_viewport(view: &EditorView, row: &Value) -> Viewport {
    let visible = row["visible"].as_array().unwrap().iter().map(range);
    Viewport::new(view.state().text(), range(&row["viewport"]), visible).unwrap()
}

fn syntax(state: &EditorState) -> Option<Arc<CppUnitSyntax>> {
    cpp_syntax_utf16(state).unwrap()
}

fn coverage(syntax: &CppUnitSyntax) -> (usize, usize, bool) {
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
    let slot = Compartment::new();
    let transactions = Arc::new(Mutex::new(Vec::new()));
    let observe = update_listener({
        let transactions = transactions.clone();
        move |update| {
            for step in update.transactions() {
                let tr = step.transaction();
                // The only effect in this replay that is not from the scheduler is detach.
                let publish = !tr.effects.is_empty() && syntax(&tr.state).is_some();
                transactions.lock().unwrap().push(json!([
                    tr.doc_changed(),
                    tr.effects.len(),
                    publish,
                    tr.annotation(Transaction::add_to_history_annotation())
                ]));
            }
            Ok(())
        }
    });
    let doc = stock_doc();
    let mut view = editor(
        &doc,
        Extension::group([
            slot.of(cpp_language().stock_viewport_extension_utf16(EDIT_ROUNDS)),
            observe,
        ]),
    );
    view.set_viewport(row_viewport(&view, &row_for("mount")))
        .unwrap();
    let mut scheduler = CppUnitScheduler::new(&view).unwrap();
    let mut retained = None;
    for row in rows().take_while(|row| row["step"] != "configured mount") {
        let step = row["step"].as_str().unwrap();
        let previous = scheduler.idle_work();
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
            "accepted selection" => scheduler.update(&select(&mut view)).unwrap(),
            "accepted edit" | "edit before detach" => {
                let len = view.state().text().len();
                let old = view.state().clone();
                let published = syntax(&old).unwrap();
                let changes = if step == "accepted edit" {
                    edit_from_row(&row, len)
                } else {
                    change(len, 16..17, "q")
                };
                let update = dispatch_changes(&mut view, &changes);
                let target = if published.complete() {
                    None
                } else {
                    let mapped = published.parsed_to() + (update.state().text().len() - len);
                    assert!(mapped > update.viewport().interval().end);
                    retained = Some((old, published));
                    Some(mapped)
                };
                assert_eq!(row["work"], json!([["state", target, false]]));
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
        assert_eq!(
            json!(std::mem::take(&mut *transactions.lock().unwrap())),
            row["transactions"],
            "{step}"
        );
        let published = syntax(view.state());
        let to: Option<usize> = serde_json::from_value(row["covered"].clone()).unwrap();
        let end: usize = serde_json::from_value(row["treeEnd"].clone()).unwrap();
        let mut expected = to.map(|to| (to, end, to == len));
        if step == "accepted edit" {
            assert_eq!(row["stop"]["cold"]["end"], end);
            assert_eq!(row["stop"]["fragments"], json!([]));
        }
        if step == "edited visible" {
            // Compare native against the cold browser at the same cutoff.
            // Mapped Tree objects make the actual browser root longer.
            let cold = &row["stop"]["cold"];
            let mapped = &row["stop"]["mapped"];
            assert_eq!(cold["shared"], 0);
            assert_eq!(mapped["end"], end);
            assert!(mapped["shared"].as_u64().unwrap() > 0);
            assert!(mapped["advances"].as_u64().unwrap() < cold["advances"].as_u64().unwrap());
            let cold_end = serde_json::from_value::<usize>(cold["end"].clone()).unwrap();
            assert!(cold_end < end);
            expected.as_mut().unwrap().1 = cold_end;
        }
        assert_eq!(published.as_deref().map(coverage), expected, "{step}");
        if let Some(published) = published {
            assert_eq!(published.text(), view.state().text());
        }
    }
    let (old, published) = retained.unwrap();
    assert!(Arc::ptr_eq(&published, &syntax(&old).unwrap()));
    assert_eq!(published.text(), &doc);
    assert_eq!(coverage(&published), (130811, 130812, false));
}

#[test]
fn configured_prefixes_follow_the_accepted_rewrite_not_the_draft() {
    let doc = configured_doc();
    let slot = Compartment::new();
    let marker = NodeProp::new();
    let facet = LanguageFacet::new(None);
    let configured = cpp_language()
        .configure(None, Some("configured-cpp"))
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
            units("int draft;")
        );
        assert!(plan.effects.is_empty());
        // The original unit is restored, but this is still an edit.
        plan.changes = ChangeSet::of(
            plan.changes.desc().length(),
            [Change::new(4..5, Text::from_units(&[112])?)],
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
    let initial = syntax(&start).unwrap();
    let mut worker = CppUnitViewport::default();
    let stage = |worker: &mut CppUnitViewport, state: &EditorState| {
        assert!(worker.ensure(state, 3200, 4096).unwrap().1.is_some());
        worker.publication_plan(state).unwrap().unwrap()
    };
    let stale = stage(&mut worker, &start);
    let draft = TransactionPlan::new(change(doc.len(), 4..5, "draft"));
    let mapped = start
        .resolve_transaction(&[stale.as_spec(), draft.as_spec()])
        .unwrap();
    assert!(mapped.effects.is_empty());
    let accepted = view.dispatch(&[draft.as_spec()]).unwrap();
    assert!(accepted.doc_changed());
    assert_eq!(accepted.state().text(), &doc);
    assert!(accepted.transactions()[0].transaction().effects.is_empty());
    assert_eq!(
        json!(
            String::from_utf16(&accepted.state().text().line(1).unwrap().text.to_units()).unwrap()
        ),
        row_for("configured rewrite")["accepted"]
    );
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
        let target = if step == "configured mount" {
            3000
        } else {
            accepted.viewport().interval().end
        };
        assert_eq!(range(&row["viewport"]), accepted.viewport().interval());
        assert_eq!(state.text().len(), row["len"]);
        assert_eq!(
            row["work"],
            json!([["state", target, step == "configured mount"]])
        );
        assert_eq!(json!(syntax.parsed_to()), row["covered"], "{step}");
        let root = syntax.tree().root();
        assert_eq!(json!(root.range().end), row["treeEnd"], "{step}");
        assert_eq!(json!(root.name()), row["top"]);
        assert_eq!(json!(root.prop(&marker)), row["marker"]);
        let declarations: Vec<_> = root
            .children()
            .filter(|node| node.name() == "Declaration")
            .map(|node| [node.range().start, node.range().end])
            .collect();
        assert_eq!(json!(declarations), row["children"]);
        assert!(syntax.language() == &configured);
        assert_eq!(syntax.text(), &doc);
        assert_eq!(
            json!(
                state
                    .language_data_at::<&str>("probe", 2, Assoc::After)
                    .unwrap()
            ),
            row["data"]
        );
    }
    assert_eq!(
        &start.text().to_units()[2999..3004],
        &[0xd83d, 0xde00, 0xd800, 13, 41]
    );
    assert_eq!(start.line_break(), &[58, 58]);
    let mut cold = CppUnitViewport::default();
    assert!(cold.available(&start, 3000).unwrap());
    assert!(!cold.available(&start, 3001).unwrap());
    let stale = stage(&mut cold, view.state());
    let update = view
        .dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(cpp_language().stock_viewport_extension_utf16(EDIT_ROUNDS))],
            ..Default::default()
        }])
        .unwrap();
    let replacement = syntax(update.state()).unwrap();
    assert!(replacement.language() == cpp_language());
    assert_eq!(replacement.parsed_to(), 3000);
    assert!(Arc::ptr_eq(
        &replacement,
        &syntax(&stale.apply(view.state()).unwrap().state).unwrap()
    ));
    assert!(Arc::ptr_eq(&initial, &syntax(&start).unwrap()));
    // A mode switch on the same handle must also create a new revision.
    let stale = stage(&mut cold, view.state());
    let update = view
        .dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(cpp_language().viewport_extension_utf16())],
            ..Default::default()
        }])
        .unwrap();
    assert!(syntax(update.state()).is_none());
    assert!(syntax(&stale.apply(view.state()).unwrap().state).is_none());
}

#[test]
fn edit_rounds_are_not_browser_milliseconds() {
    let doc = configured_doc();
    let fast = row_for("configured rewrite");
    let slow = row_for("configured slower clock");
    assert_eq!(
        (fast["tick"].as_u64(), slow["tick"].as_u64()),
        (Some(21), Some(11))
    );
    assert_eq!(fast["accepted"], slow["accepted"]);
    assert_eq!(fast["work"], slow["work"]);
    assert_ne!(fast["covered"], slow["covered"]);
    let changes = change(doc.len(), 4..5, "p");
    let cold = editor(&doc, cpp_language().viewport_extension_utf16());
    let single = editor(
        &doc,
        cpp_language().stock_viewport_extension_utf16(NonZeroUsize::MIN),
    );
    let edited = single.state().update(&changes, None).unwrap().state;
    assert_eq!(coverage(&syntax(&edited).unwrap()), (2, 3, false));
    for (quota, row) in [(2, fast), (3, slow)] {
        let view = editor(
            &doc,
            cpp_language().stock_viewport_extension_utf16(NonZeroUsize::new(quota).unwrap()),
        );
        let edited = view.state().update(&changes, None).unwrap().state;
        let target = row["covered"].as_u64().unwrap() as usize;
        let end = row["treeEnd"].as_u64().unwrap() as usize;
        let (rounds, ready) = CppUnitViewport::default()
            .ensure(cold.state(), target, 64)
            .unwrap();
        assert!(rounds <= 64);
        assert_eq!(coverage(&ready.unwrap()), (target, end, false));
        assert_eq!(
            coverage(&syntax(&edited).unwrap()),
            (target, end, false),
            "quota {quota}"
        );
    }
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
            cpp_language().stock_viewport_extension_utf16(EDIT_ROUNDS),
            config.into(),
        ]),
    );
    let mut scheduler = CppUnitScheduler::new(&view).unwrap();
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
    scheduler.update(&select(&mut view)).unwrap();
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
fn strict_stock_reports_an_error_beyond_the_edit_quota_in_idle() {
    let strict = cpp_language().configure(Some(true), None);
    let stock = strict.stock_viewport_extension_utf16(NonZeroUsize::MIN);
    let doc = Text::from_lines(&[&units("int p;"), &[]]).unwrap();
    let pos = doc.len();
    let bad = change(pos, pos..pos, "@");
    let bad_doc = bad.apply(&doc).unwrap();
    let error = strict.parse_utf16(&bad_doc.to_units()).unwrap_err();
    assert!(matches!(error, ParseError::UnexpectedToken { offset, .. } if offset == pos));
    let browser = row_for("strict errors");
    assert_eq!(browser["install"], pos);
    assert_eq!(browser["edit"], pos);
    let sync = editor(&doc, strict.utf16_extension());
    assert!(matches!(sync.state().update(&bad, None),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(e))) if e == error));

    let mut view = editor(&doc, stock);
    assert!(syntax(view.state()).unwrap().complete());
    let mut scheduler = CppUnitScheduler::new(&view).unwrap();
    assert!(scheduler.idle_work().is_none());
    let update = dispatch_changes(&mut view, &bad);
    assert_eq!(update.state().text(), &bad_doc);
    assert!(!syntax(update.state()).is_some_and(|tree| tree.complete()));
    scheduler.update(&update).unwrap();
    let work = scheduler.idle_work().unwrap();
    assert_eq!(
        scheduler.run_idle(&mut view, &work, 64),
        Err(CppUnitViewportError::Parse(error))
    );
    assert!(view.state().same_snapshot(update.state()));
    assert!(scheduler.idle_work().is_none());
    let repair = change(pos + 1, pos..pos + 1, "");
    let update = dispatch_changes(&mut view, &repair);
    scheduler.update(&update).unwrap();
    assert_eq!(view.state().text(), &doc);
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
