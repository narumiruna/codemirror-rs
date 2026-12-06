use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use codemirror_autocomplete::autocomplete::utf16::completion_sources_at;
use codemirror_languages::{
    language::{
        LanguageData,
        xml::{
            XmlUnitScheduler, XmlUnitSyntax, XmlUnitViewport, XmlUnitViewportError,
            utf16::{XmlElementSpec, XmlSchema, xml_schema_source},
            xml_syntax_utf16,
        },
    },
    language_data::xml_language,
};
use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, Compartment, EditorSelection,
        EditorState, Extension, StateConfig, Text, TextInput, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

fn units(str: &str) -> Vec<u16> {
    str.encode_utf16().collect()
}

fn fixture_doc() -> Text {
    let head = units("<root>");
    let tail = units("</root>");
    let mut line = units("<item>");
    line.extend([0xd800, 0xd83d, 0xde00, 13]);
    line.extend([120; 76]);
    line.extend(units("</item>"));
    let mut lines: Vec<&[u16]> = vec![&line; 2802];
    lines[0] = &head;
    lines[2801] = &tail;
    Text::from_lines(&lines).unwrap()
}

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

fn range(value: &Value) -> Range<usize> {
    let [from, to] = serde_json::from_value::<[usize; 2]>(value.clone()).unwrap();
    from..to
}

fn row_viewport(view: &EditorView, row: &Value) -> Viewport {
    let visible = row["visible"].as_array().unwrap().iter().map(range);
    Viewport::new(view.state().text(), range(&row["viewport"]), visible).unwrap()
}

fn syntax(state: &EditorState) -> Option<Arc<XmlUnitSyntax>> {
    xml_syntax_utf16(state).unwrap()
}

fn coverage(syntax: &XmlUnitSyntax) -> (usize, usize, bool) {
    (
        syntax.parsed_to(),
        syntax.tree().root().range().end,
        syntax.complete(),
    )
}

fn schema_extension() -> Extension {
    let root = units("root");
    let item = units("item");
    let source = xml_schema_source(XmlSchema {
        elements: &[
            XmlElementSpec {
                name: &root,
                top: true,
                children: Some(&[&item]),
                ..Default::default()
            },
            XmlElementSpec {
                name: &item,
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    xml_language().utf16_data(LanguageData::default().with("autocomplete", source))
}

#[test]
fn pinned_chromium_geometry_published_prefixes_and_idle_work() {
    let slot = Compartment::new();
    let mut view = editor(
        &fixture_doc(),
        Extension::group([
            // Two rounds match these edited prefixes, not a browser time slice.
            slot.of(xml_language().stock_viewport_extension_utf16(NonZeroUsize::new(2).unwrap())),
            schema_extension(),
            StateConfig::default()
                .with_change_filter(|_, _| ChangePermission::Reject)
                .into(),
        ]),
    );
    let mut scheduler = None;
    let mut known_item = None;
    for line in include_str!("fixtures/xml_unit_schedule.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let step = row["step"].as_str().unwrap();
        if step == "mount" {
            view.set_viewport(row_viewport(&view, &row)).unwrap();
            scheduler = Some(XmlUnitScheduler::new(&view).unwrap());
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
                assert!(update.selection_set());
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
                    Change::new(1..2, Text::from_units(&[97]).unwrap())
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
                let accepted = view
                    .dispatch(&[TransactionSpec {
                        unfiltered: true,
                        ..spec
                    }])
                    .unwrap();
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
                    for _ in 0..16 {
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
        // Report browser geometry for scrolling, but let the native view map
        // its accepted geometry through transactions (no report after edits).
        assert_eq!(view.viewport(), &row_viewport(&view, &row), "{step}");
        let len: usize = serde_json::from_value(row["len"].clone()).unwrap();
        assert_eq!(view.state().text().len(), len, "{step}");
        assert_eq!(
            scheduler.idle_work().is_some(),
            row["pending"].as_bool().unwrap(),
            "{step}"
        );
        let published = syntax(view.state());
        let expected: Option<usize> = serde_json::from_value(row["covered"].clone()).unwrap();
        assert_eq!(
            published.as_ref().map(|s| s.parsed_to()),
            expected,
            "{step}"
        );
        if let Some(published) = published {
            assert_eq!(published.text(), view.state().text());
            assert_eq!(published.complete(), published.parsed_to() == len);
            let end = published.tree().root().range().end;
            let browser_end: usize = serde_json::from_value(row["treeEnd"].clone()).unwrap();
            if step == "edited visible" {
                // Chromium reuses mapped fragments and crosses the cutoff farther.
                let [cold, reused]: [usize; 2] =
                    serde_json::from_value(row["fragmentEnds"].clone()).unwrap();
                assert_eq!((end, browser_end), (cold, reused));
                assert!(reused > cold);
            } else {
                assert_eq!(end, browser_end, "{step}");
            }
        }
        if let Some(probes) = row["schema"].as_array() {
            for probe in probes {
                let pos: usize = serde_json::from_value(probe[0].clone()).unwrap();
                let sources = completion_sources_at(view.state(), pos).unwrap();
                assert_eq!(sources.len(), 1);
                let out = sources[0](view.state(), pos, true).unwrap().unwrap();
                let labels: Vec<_> = out
                    .options
                    .iter()
                    .map(|o| String::from_utf16(&o.label).unwrap())
                    .collect();
                assert_eq!(
                    json!([out.from, out.to, labels]),
                    probe[1],
                    "{step} at {pos}"
                );
                if labels == ["item"] {
                    if let Some(known) = &known_item {
                        assert!(Arc::ptr_eq(known, &out.options[0]));
                    } else {
                        known_item = Some(out.options[0].clone());
                    }
                }
            }
        }
    }
}

#[test]
fn bounded_prefix_is_for_the_final_candidate_and_publication_is_revision_bound() {
    let xml = xml_language();
    let slot = Compartment::new();
    let rounds = NonZeroUsize::new(2).unwrap();
    let config = StateConfig::default().with_candidate_filter(|candidate| {
        let mut plan = candidate.plan().clone();
        if !plan.doc_changed() {
            return Ok(CandidateFilterResult::Keep);
        }
        let draft = syntax(candidate.state()?).unwrap();
        assert_eq!(draft.text().to_units()[..4], units("<x/>"));
        assert_eq!(coverage(&draft), (1, 2, false));
        assert!(plan.effects.is_empty());
        // Replace the draft with a same-unit edit. It has a different prefix
        // but still changes the revision even though the text is identical.
        plan.changes = ChangeSet::of(
            plan.changes.desc().length(),
            [Change::new(0..1, Text::from_units(&[60])?)],
        )?;
        Ok(CandidateFilterResult::Replace(plan))
    });
    let doc = fixture_doc();
    let mut view = editor(
        &doc,
        Extension::group([
            slot.of(xml.stock_viewport_extension_utf16(rounds)),
            config.into(),
        ]),
    );
    let start = view.state().clone();
    let mut worker = XmlUnitViewport::default();
    let stage = |worker: &mut XmlUnitViewport, state: &EditorState| {
        let ready = worker.ensure(state, 4000, 4096).unwrap().1.unwrap();
        assert_eq!(ready.parsed_to(), 4000);
        worker.publication_plan(state).unwrap().unwrap()
    };
    let stale = stage(&mut worker, &start);
    let changes = ChangeSet::of(
        doc.len(),
        [Change::new(0..0, Text::from_units(&units("<x/>")).unwrap())],
    )
    .unwrap();
    let plan = TransactionPlan::new(changes);
    let mapped = start
        .resolve_transaction(&[stale.as_spec(), plan.as_spec()])
        .unwrap();
    assert!(mapped.effects.is_empty());
    let update = view.dispatch(&[plan.as_spec()]).unwrap();
    assert!(update.doc_changed());
    let prefix = syntax(view.state()).unwrap();
    assert_eq!(prefix.text(), &doc);
    assert_eq!(coverage(&prefix), (4, 5, false));
    assert_eq!(coverage(&syntax(&start).unwrap()), (3000, 3007, false));
    assert!(Arc::ptr_eq(
        &prefix,
        &syntax(&stale.apply(view.state()).unwrap().state).unwrap()
    ));
    assert!(worker.publication_plan(view.state()).unwrap().is_none());

    let stale = stage(&mut worker, view.state());
    let configured = xml.configure(None, Some("replacement XML"));
    view.dispatch(&[TransactionSpec {
        effects: &[slot.reconfigure(configured.stock_viewport_extension_utf16(rounds))],
        ..Default::default()
    }])
    .unwrap();
    let replacement = syntax(view.state()).unwrap();
    assert_eq!(coverage(&replacement), (3000, 3007, false));
    assert!(replacement.language() == &configured);
    assert!(std::ptr::eq(
        replacement.tree().root().node_type().unwrap(),
        configured.node_types().find(|row| row.is_top()).unwrap()
    ));
    assert!(Arc::ptr_eq(
        &replacement,
        &syntax(&stale.apply(view.state()).unwrap().state).unwrap()
    ));
}

#[test]
fn split_surrogate_coverage_survives_a_filtered_idle_publication() {
    let mut line = units("<r>");
    line.resize(2999, 120);
    line.extend([0xd83d, 0xde00, 0xd800, 13]);
    let mut tail = vec![120; 1200];
    tail.extend(units("</r>"));
    let doc = Text::from_lines(&[&line, &tail]).unwrap();
    let reject = Arc::new(AtomicBool::new(true));
    let config = StateConfig::default().with_candidate_filter({
        let reject = reject.clone();
        move |candidate| {
            let mut plan = candidate.plan().clone();
            if !plan.effects.is_empty() && reject.load(Ordering::Relaxed) {
                assert!(!plan.doc_changed());
                assert_eq!(plan.effects.len(), 1);
                plan.effects.clear();
                return Ok(CandidateFilterResult::Replace(plan));
            }
            Ok(CandidateFilterResult::Keep)
        }
    });
    let mut view = editor(
        &doc,
        Extension::group([
            xml_language().stock_viewport_extension_utf16(NonZeroUsize::MIN),
            config.into(),
        ]),
    );
    let initial = syntax(view.state()).unwrap();
    assert_eq!(coverage(&initial), (3000, 3001, false));
    assert_eq!(initial.text(), &doc);
    let worker = XmlUnitViewport::default();
    assert!(worker.available(view.state(), 3000).unwrap());
    assert!(!worker.available(view.state(), 3001).unwrap());
    let mut scheduler = XmlUnitScheduler::new(&view).unwrap();
    let report = view
        .set_viewport(Viewport::new(&doc, 0..3001, []).unwrap())
        .unwrap()
        .unwrap();
    scheduler.update(&report).unwrap();
    let rejected = scheduler
        .run_idle(&mut view, &scheduler.idle_work().unwrap(), 32)
        .unwrap()
        .unwrap();
    assert_eq!(rejected.target, 3001);
    assert!(!rejected.published);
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
    let published = scheduler
        .run_idle(&mut view, &scheduler.idle_work().unwrap(), 0)
        .unwrap()
        .unwrap();
    assert_eq!(published.target, 3001);
    assert_eq!(published.rounds, 0);
    assert!(published.published);
    assert_eq!(
        coverage(&syntax(view.state()).unwrap()),
        (3001, 3002, false)
    );
}

#[test]
fn stock_strict_worker_reports_an_error_beyond_the_edit_quota_and_recovers() {
    let strict = xml_language().configure(Some(true), None);
    let extension = strict.stock_viewport_extension_utf16(NonZeroUsize::MIN);
    let invalid = Text::from_units(&units("<r/>😀&")).unwrap();
    let valid = Text::from_units(&units("<r/>😀")).unwrap();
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
    let change = Change::new(valid.len()..valid.len(), Text::from_units(&[38]).unwrap());
    let changes = ChangeSet::of(valid.len(), [change]).unwrap();
    let update = view
        .dispatch(&[TransactionPlan::new(changes).as_spec()])
        .unwrap();
    assert!(update.doc_changed());
    assert_eq!(view.state().text(), &invalid);
    assert!(!syntax(view.state()).is_some_and(|tree| tree.complete()));
    let mut worker = XmlUnitViewport::default();
    assert!(
        matches!(worker.ensure(view.state(), invalid.len(), 64), Err(XmlUnitViewportError::Parse(e)) if e == error)
    );
    assert!(view.state().same_snapshot(update.state()));
    assert!(worker.publication_plan(view.state()).unwrap().is_none());
    let changes = ChangeSet::of(
        invalid.len(),
        [Change::new(
            valid.len()..invalid.len(),
            Text::from_units(&[]).unwrap(),
        )],
    )
    .unwrap();
    view.dispatch(&[TransactionPlan::new(changes).as_spec()])
        .unwrap();
    assert_eq!(view.state().text(), &valid);
    let repaired = worker
        .force(view.state(), valid.len(), 64)
        .unwrap()
        .unwrap()
        .state;
    assert_eq!(
        coverage(&syntax(&repaired).unwrap()),
        (valid.len(), valid.len(), true)
    );
    assert_eq!(syntax(&previous).unwrap().text(), &valid);
}
