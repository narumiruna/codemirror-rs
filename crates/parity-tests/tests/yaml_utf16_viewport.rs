use std::sync::Arc;

use codemirror_rs::{
    Assoc, Transaction,
    language::{
        LanguageData,
        lezer::{LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError},
        utf16::{IndentContext, IndentOptions, foldable, get_indentation},
        yaml::{YamlUnitSyntax, YamlUnitViewport, YamlUnitViewportError, yaml_syntax_utf16},
    },
    language_data::{json_language, yaml_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn fixture(index: usize) -> Value {
    serde_json::from_str(
        include_str!("fixtures/yaml_utf16_viewport.jsonl")
            .lines()
            .nth(index)
            .unwrap(),
    )
    .unwrap()
}

fn at(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(text: &Text, extensions: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        Extension::group([StateConfig::new(&[124, 124], false).into(), extensions]),
    )
    .unwrap()
}

fn change(length: usize, spec: &Value) -> ChangeSet {
    ChangeSet::of(
        length,
        [Change::new(
            at(&spec[0])..at(&spec[1]),
            text(&json!([spec[2]])),
        )],
    )
    .unwrap()
}

fn rows(syntax: &YamlUnitSyntax) -> Value {
    let mut result = Vec::new();
    let mut pending = vec![(0, syntax.tree().root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        result.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(result)
}

fn queries(state: &EditorState, row: &Value) -> Value {
    let cx = IndentContext::new(state, IndentOptions::default()).unwrap();
    let columns: Vec<_> = row["probes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pos| get_indentation(&cx, at(pos)).unwrap())
        .collect();
    let folds: Vec<_> = row["folds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| foldable(state, at(&line[0])..at(&line[1])).map(|span| [span.start, span.end]))
        .collect();
    let probe = at(&row["probes"][1]);
    json!({"columns": columns, "folds": folds, "data": state.language_data_at::<&str>("probe", probe, Assoc::After).unwrap()})
}

fn inspect(state: &EditorState, row: &Value, expected: &Value) {
    let snapshot = yaml_syntax_utf16(state).unwrap().unwrap();
    assert_eq!(snapshot.text(), state.text());
    assert_eq!(rows(&snapshot), expected["rows"]);
    let mut services = expected.clone();
    services.as_object_mut().unwrap().remove("rows");
    assert_eq!(queries(state, row), services);
}

fn publish(
    worker: &mut YamlUnitViewport,
    state: &EditorState,
    at: usize,
    rounds: usize,
) -> EditorState {
    worker.force(state, at, rounds).unwrap().unwrap().state
}

#[test]
fn exact_unit_cutoffs_are_private_until_adoption() {
    let row = fixture(0);
    let language = yaml_language();
    let text = text(&row["lines"]);
    let mut state = state(
        &text,
        Extension::group([
            language.viewport_extension_utf16(),
            language.utf16_data(LanguageData::default().with("probe", "yaml")),
        ]),
    );
    let mut work = YamlUnitViewport::default();
    let end = text.len();
    assert!(yaml_syntax_utf16(&state).unwrap().is_none());
    assert_eq!(
        queries(&state, &row),
        json!({"columns": [null, null, null, null], "folds": [null, null], "data": []})
    );
    assert_eq!(language.find_regions_utf16(&state).unwrap(), vec![0..end]);
    assert!(
        !language
            .is_active_at_utf16(&state, end, Assoc::After)
            .unwrap()
    );
    assert!(!work.available(&state, 0).unwrap());
    let (rounds, ready) = work.ensure(&state, end + 1, 300).unwrap();
    assert_eq!(rounds, 0);
    assert!(ready.is_none());
    assert!(work.ensure(&state, end, 1).unwrap().1.is_none());
    // A lower request after an unfinished EOF request must not panic.
    let (rounds, stage) = work.ensure(&state, 0, 0).unwrap();
    assert_eq!(rounds, 0);
    assert_eq!(stage.unwrap().parsed_to(), 0);

    let mut retained = Vec::new();
    let mut old_ticket = None;
    for stage in row["stages"].as_array().unwrap() {
        let target = at(&stage["at"]);
        let before = queries(&state, &row);
        let previous = yaml_syntax_utf16(&state).unwrap();
        let ready = (0..4096)
            .find_map(|_| {
                let (rounds, result) = work.ensure(&state, target, 1).unwrap();
                assert!(rounds <= 1);
                if result.is_none() {
                    assert_eq!(rounds, 1);
                }
                result
            })
            .expect("target reached");
        assert_eq!(ready.parsed_to(), target);
        assert_eq!(ready.complete(), target == end);
        if target < end {
            assert!(ready.tree().root().range().end > target);
        }
        assert_eq!(rows(&ready), stage["published"]["rows"]);
        assert_eq!(
            json!([target, target + 1].map(|pos| work.available(&state, pos).unwrap())),
            stage["available"]
        );
        assert_eq!(queries(&state, &row), before);
        match previous {
            Some(old) => assert!(Arc::ptr_eq(
                &old,
                &yaml_syntax_utf16(&state).unwrap().unwrap()
            )),
            None => assert!(yaml_syntax_utf16(&state).unwrap().is_none()),
        }
        let mut plan = work.publication_plan(&state).unwrap().unwrap();
        assert!(!plan.doc_changed());
        assert_eq!(
            plan.annotation(Transaction::add_to_history_annotation()),
            Some(&false)
        );
        if old_ticket.is_none() {
            old_ticket = Some(plan.clone());
        }
        plan.selection = Some(EditorSelection::single(target, target));
        let adopted = plan.apply(&state).unwrap().state;
        assert_eq!(adopted.selection().main().head(), target);
        assert!(Arc::ptr_eq(
            &ready,
            &yaml_syntax_utf16(&adopted).unwrap().unwrap()
        ));
        inspect(&adopted, &row, &stage["published"]);
        assert!(work.force(&adopted, target, 0).unwrap().is_none());
        retained.push((adopted.clone(), &stage["published"]));
        state = adopted;
    }
    // An older same-revision effect cannot replace the complete tree.
    let stale = old_ticket.unwrap().apply(&state).unwrap().state;
    assert!(Arc::ptr_eq(
        &yaml_syntax_utf16(&state).unwrap().unwrap(),
        &yaml_syntax_utf16(&stale).unwrap().unwrap()
    ));
    assert!(YamlUnitViewport::default().available(&state, end).unwrap());
    for (state, expected) in retained {
        inspect(&state, &row, expected);
    }
}

#[test]
fn a_stage_resumes_only_after_an_eligible_unread_tail_edit() {
    let row = fixture(0);
    let initial = state(
        &text(&row["lines"]),
        Extension::group([
            yaml_language().viewport_extension_utf16(),
            yaml_language().utf16_data(LanguageData::default().with("probe", "yaml")),
        ]),
    );
    let stage = &row["stages"][1];
    let stop = at(&stage["at"]);
    let before = initial.text();
    assert_eq!(before.to_units()[stop], 0xde00);
    let low_half = Change::new(stop..stop + 1, Text::from_lines(&[&[0xdc00]]).unwrap());
    let unread = change(before.len(), &row["edit"]);
    for (edit, reuse) in [
        (unread, true),
        (ChangeSet::of(before.len(), [low_half]).unwrap(), false),
    ] {
        let mut work = YamlUnitViewport::default();
        let (prefix_rounds, ready) = work.ensure(&initial, stop, 4096).unwrap();
        assert!(prefix_rounds > 0);
        let ready = ready.unwrap();
        let ticket = work.publication_plan(&initial).unwrap().unwrap();
        let old = publish(&mut work, &initial, stop, 0);
        let mut mixed = ticket.clone();
        mixed.changes = edit;
        let edited = mixed.apply(&old).unwrap().state;
        assert!(yaml_syntax_utf16(&edited).unwrap().is_none());
        assert!(!work.available(&edited, stop).unwrap());
        assert!(work.publication_plan(&edited).unwrap().is_none());
        let end = edited.text().len();
        let (_, pending) = work.ensure(&edited, end, 0).unwrap();
        assert!(pending.is_none());
        let (resumed, result) = work.ensure(&edited, end, 4096).unwrap();
        let (cold, expected) = YamlUnitViewport::default()
            .ensure(&edited, end, 4096)
            .unwrap();
        assert_eq!(cold, resumed + if reuse { prefix_rounds } else { 0 });
        let result = result.unwrap();
        assert!(result.complete());
        assert_eq!(rows(&result), rows(&expected.unwrap()));
        let adopted = publish(&mut work, &edited, end, 0);
        if reuse {
            inspect(&adopted, &row, &row["edited"]);
        }
        assert!(Arc::ptr_eq(
            &ready,
            &yaml_syntax_utf16(&old).unwrap().unwrap()
        ));
        inspect(&old, &row, &stage["published"]);
    }
}

#[test]
fn strict_work_errors_do_not_reject_edits_or_discard_coverage() {
    let row = fixture(1);
    let text = text(&row["lines"]);
    let strict = yaml_language().configure(Some(true), None);
    let initial = state(&text, strict.viewport_extension_utf16());
    let edit = change(text.len(), &row["edit"]);
    let mut work = YamlUnitViewport::default();
    let original = publish(&mut work, &initial, text.len(), 4096);
    let edited = original.update(&edit, None).unwrap().state;
    assert!(yaml_syntax_utf16(&edited).unwrap().is_none());
    let cutoff = at(&row["cutoff"]);
    let ready = work.ensure(&edited, cutoff, 4096).unwrap().1.unwrap();
    assert_eq!(rows(&ready), row["partial"]["rows"]);
    let end = edited.text().len();
    let error = work.force(&edited, end, 4096).err().unwrap();
    assert!(
        matches!(error, YamlUnitViewportError::Parse(ParseError::UnexpectedToken { offset, .. }) if offset == at(&row["error"]["offset"]))
    );
    assert_eq!(work.ensure(&edited, end, 0).err(), Some(error));
    assert!(yaml_syntax_utf16(&edited).unwrap().is_none());
    let partial = publish(&mut work, &edited, cutoff, 0);
    assert!(Arc::ptr_eq(
        &ready,
        &work.ensure(&partial, cutoff, 0).unwrap().1.unwrap()
    ));
    assert!(work.publication_plan(&partial).unwrap().is_none());
    let offset = at(&row["error"]["offset"]);
    let undo = ChangeSet::of(
        end,
        [Change::new(
            offset..offset + 1,
            text.slice(offset..offset + 2).unwrap(),
        )],
    )
    .unwrap();
    let fixed = partial.update(&undo, None).unwrap().state;
    let fixed = publish(&mut work, &fixed, text.len(), 4096);
    for snapshot in [&original, &fixed] {
        assert_eq!(
            rows(&yaml_syntax_utf16(snapshot).unwrap().unwrap()),
            row["complete"]["rows"]
        );
    }
    let synchronous = state(&text, strict.utf16_extension());
    assert!(yaml_syntax_utf16(&synchronous).unwrap().unwrap().complete());
    assert!(!work.available(&synchronous, 0).unwrap());
    assert!(synchronous.update(&edit, None).is_err());
}

#[test]
fn oversize_viewport_reports_its_startup_error_without_live_rounds() {
    let units = vec![0xd800; (1 << 20) + 1];
    let text = Text::from_lines(&[&units]).unwrap();
    let initial = state(&text, yaml_language().viewport_extension_utf16());
    let mut work = YamlUnitViewport::default();
    let error = YamlUnitViewportError::Parse(ParseError::LimitExceeded { offset: 0 });
    for budget in [0, 1] {
        assert_eq!(work.ensure(&initial, 0, budget).err(), Some(error));
    }
    assert!(!work.available(&initial, 0).unwrap());
    assert!(work.publication_plan(&initial).unwrap().is_none());
    let edit = ChangeSet::of(text.len(), [Change::new(0..text.len(), Text::default())]).unwrap();
    let empty = initial.update(&edit, None).unwrap().state;
    let published = publish(&mut work, &empty, 0, 4096);
    let syntax = yaml_syntax_utf16(&published).unwrap().unwrap();
    assert_eq!(syntax.parsed_to(), 0);
    assert!(syntax.complete());
}

#[test]
fn stale_tickets_do_not_cross_parser_or_document_revisions() {
    let row = fixture(0);
    let text = text(&row["lines"]);
    let first = yaml_language();
    let marker = NodeProp::new();
    let facet = LanguageFacet::new(None);
    let second = first.with_node_props(&[
        marker.add(|row| row.is_top().then_some(7)),
        LANGUAGE_DATA.add({
            let facet = facet.clone();
            move |row| row.is_top().then(|| Some(facet.clone()))
        }),
    ]);
    let slot = Compartment::new();
    let initial = state(
        &text,
        Extension::group([
            slot.of(first.viewport_extension_utf16()),
            first.utf16_data(LanguageData::default().with("probe", "stock")),
            facet.of_utf16(LanguageData::default().with("probe", "custom")),
        ]),
    );
    let mut work = YamlUnitViewport::default();
    let target = at(&row["stages"][1]["at"]);
    let ready = work.ensure(&initial, target, 4096).unwrap().1.unwrap();
    let ticket = work.publication_plan(&initial).unwrap().unwrap();
    let old = ticket.clone().apply(&initial).unwrap().state;
    let equal_edit = ChangeSet::of(
        text.len(),
        [Change::new(
            target..target + 1,
            text.slice(target..target + 1).unwrap(),
        )],
    )
    .unwrap();
    let edit = TransactionPlan::new(equal_edit);
    let edited = initial.update(&edit.changes, None).unwrap().state;
    let mapped = initial
        .resolve_transaction(&[ticket.as_spec(), edit.as_spec()])
        .unwrap();
    assert!(mapped.effects.is_empty());
    assert!(
        yaml_syntax_utf16(&mapped.apply(&initial).unwrap().state)
            .unwrap()
            .is_none()
    );
    let disconnected = state(&text, first.viewport_extension_utf16());
    let replacements = [
        second.viewport_extension_utf16(),
        Extension::default(),
        Extension::group([
            json_language().viewport_extension_utf16(),
            first.viewport_extension_utf16(),
        ]),
    ];
    for (i, replacement) in replacements.into_iter().enumerate() {
        let reconfigure = slot.reconfigure(replacement);
        let mut mixed = ticket.clone();
        mixed.effects.push(reconfigure.clone());
        let replaced = mixed.apply(&old).unwrap().state;
        for state in [&edited, &disconnected, &replaced] {
            assert!(work.publication_plan(state).unwrap().is_none());
            assert!(
                yaml_syntax_utf16(&ticket.clone().apply(state).unwrap().state)
                    .unwrap()
                    .is_none()
            );
        }
        if i == 0 {
            let probe = |state: &EditorState| {
                state
                    .language_data_at::<&str>("probe", target, Assoc::After)
                    .unwrap()
            };
            assert!(probe(&replaced).is_empty());
            assert!(yaml_syntax_utf16(&replaced).unwrap().is_none());
            let mut new_work = YamlUnitViewport::default();
            let adopted = publish(&mut new_work, &replaced, target, 4096);
            assert_eq!(probe(&adopted), ["custom"]);
            let snapshot = yaml_syntax_utf16(&adopted).unwrap().unwrap();
            assert_eq!(snapshot.tree().root().prop(&marker), Some(&7));
        } else {
            assert!(
                YamlUnitViewport::default()
                    .ensure(&replaced, target, 4096)
                    .unwrap()
                    .1
                    .is_none()
            );
        }
    }
    assert!(Arc::ptr_eq(
        &ready,
        &yaml_syntax_utf16(&old).unwrap().unwrap()
    ));
    assert_eq!(ready.tree().root().prop(&marker), None);
}
