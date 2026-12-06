use std::{num::NonZeroUsize, sync::Arc};

use codemirror_autocomplete::autocomplete::brackets::utf16::{close_brackets, insert_bracket};
use codemirror_language::{
    lezer::SyntaxTree,
    utf16::{
        BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
    },
};
use codemirror_languages::{
    language::{
        lezer::ParseError,
        lezer_grammar::{LezerUnitViewport, LezerUnitViewportError, lezer_syntax_utf16},
    },
    language_data::lezer_language,
};
use codemirror_state::{
    Assoc, Transaction as ByteTransaction,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateEffect, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_unit_viewport.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn document(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn at(row: &Value, key: &str) -> usize {
    serde_json::from_value(row[key].clone()).unwrap()
}

fn editor(row: &Value, head: usize, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(&document(row)),
        EditorSelection::single(head, head),
        Extension::group([extension, close_brackets()]),
    )
    .unwrap()
}

fn rows(tree: &SyntaxTree) -> Value {
    let mut rows = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let r = node.range();
        rows.push(json!([depth, node.term(), node.name(), r.start, r.end]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn snapshot(state: &EditorState, row: &Value) -> Value {
    let syntax = lezer_syntax_utf16(state).unwrap();
    let syntax_rows = syntax
        .as_ref()
        .map_or_else(|| json!([]), |s| rows(s.tree()));
    let fold = foldable(state, state.text().line(2).unwrap().range).map(|r| [r.start, r.end]);
    let bracket = match_brackets(
        state,
        at(row, "start"),
        Assoc::After,
        BracketConfig::default(),
    )
    .unwrap()
    .map(|hit| {
        json!([
            [hit.start.start, hit.start.end],
            hit.end.map(|r| [r.start, r.end]),
            hit.matched
        ])
    });
    let cx = IndentContext::new(state, IndentOptions::default()).unwrap();
    let probes: Vec<usize> = serde_json::from_value(row["probes"].clone()).unwrap();
    let indent = probes
        .into_iter()
        .map(|p| get_indentation(&cx, p).unwrap())
        .collect::<Vec<_>>();
    let quote = insert_bracket(state, &[39]).unwrap().map(|plan| {
        let changes: Value = serde_json::from_str(&plan.changes.to_json()).unwrap();
        json!([changes, plan.selection.unwrap().main().head()])
    });
    json!({"rows": syntax_rows, "fold": fold, "bracket": bracket, "indent": indent, "quote": quote})
}

fn force(
    worker: &mut LezerUnitViewport,
    state: &EditorState,
    upto: usize,
    rounds: usize,
) -> EditorState {
    worker.force(state, upto, rounds).unwrap().unwrap().state
}

fn effect(state: &EditorState, effects: Vec<StateEffect>) -> EditorState {
    let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
    plan.effects = effects;
    plan.apply(state).unwrap().state
}

#[test]
fn pinned_exact_units_and_services_only_follow_publication() {
    for row in fixtures().filter(|row| row["kind"] == "syntax") {
        let language = lezer_language().configure(Some(row["strict"] == true), None);
        let slot = Compartment::new();
        let state = editor(
            &row,
            at(&row, "head"),
            slot.of(language.viewport_extension_utf16()),
        );
        assert_eq!(snapshot(&state, &row), row["before"]);
        let split = at(&row, "split");
        assert_eq!(state.text().to_units()[split], 0xde00);
        let mut worker = LezerUnitViewport::default();
        let len = state.text().len();
        assert!(worker.ensure(&state, len + 1, 100).unwrap().1.is_none());
        assert!(worker.ensure(&state, len, 1).unwrap().1.is_none());
        assert!(!worker.available(&state, split).unwrap());
        // A smaller target after an unresolved EOF request must not panic or
        // consume work through EOF. Drive a single live round at a time.
        let staged = (0..100)
            .find_map(|_| {
                let (rounds, stage) = worker.ensure(&state, split, 1).unwrap();
                assert!(rounds <= 1);
                stage
            })
            .expect("split reached within the test budget");
        assert_eq!(staged.parsed_to(), split);
        assert!(!staged.complete());
        assert!(staged.tree().root().range().end > split);
        assert_eq!(rows(staged.tree()), row["staged"]);
        assert_eq!(staged.text(), state.text());
        assert_eq!(snapshot(&state, &row), row["before"]);
        assert!(worker.available(&state, split).unwrap());
        assert!(!worker.available(&state, split + 1).unwrap());
        assert!(!worker.available(&state, len).unwrap());

        let mut ticket = worker.publication_plan(&state).unwrap().unwrap();
        assert_eq!(
            ticket.annotations[0].get(ByteTransaction::add_to_history_annotation()),
            Some(&false)
        );
        ticket.selection = Some(EditorSelection::single(at(&row, "head"), at(&row, "head")));
        let prefix = ticket.clone().apply(&state).unwrap().state;
        assert!(Arc::ptr_eq(
            &staged,
            &lezer_syntax_utf16(&prefix).unwrap().unwrap()
        ));
        assert_eq!(snapshot(&prefix, &row), row["partial"]);
        let separate = LezerUnitViewport::default();
        assert!(separate.available(&prefix, split).unwrap());
        assert!(worker.force(&prefix, split, 0).unwrap().is_none());
        let close = at(&row, "close");
        let closed = force(&mut worker, &prefix, close, 100);
        assert_eq!(snapshot(&closed, &row), row["closed"]);
        let complete = force(&mut worker, &closed, len, 100);
        let syntax = lezer_syntax_utf16(&complete).unwrap().unwrap();
        assert_eq!(syntax.parsed_to(), len);
        assert!(syntax.complete());
        assert_eq!(snapshot(&complete, &row), row["full"]);
        assert!(Arc::ptr_eq(
            &syntax,
            &lezer_syntax_utf16(&effect(&complete, ticket.effects.clone()))
                .unwrap()
                .unwrap()
        ));

        let (from, to, insert): (usize, usize, Vec<u16>) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let edit = ChangeSet::of(
            len,
            [Change::new(from..to, Text::from_lines(&[&insert]).unwrap())],
        )
        .unwrap();
        let mut edit_plan = TransactionPlan::new(edit);
        edit_plan.effects.clone_from(&ticket.effects);
        let edited = edit_plan.apply(&complete).unwrap().state;
        assert!(lezer_syntax_utf16(&edited).unwrap().is_none());
        assert!(worker.publication_plan(&edited).unwrap().is_none());
        let edited = force(&mut worker, &edited, edited.text().len(), 100);
        assert_eq!(snapshot(&edited, &row), row["edited"]);

        let replaced = effect(
            &edited,
            vec![
                slot.reconfigure(
                    language
                        .configure(None, Some("replacement"))
                        .viewport_extension_utf16(),
                ),
            ],
        );
        assert!(lezer_syntax_utf16(&replaced).unwrap().is_none());
        assert!(!worker.available(&replaced, split).unwrap());
        let replaced = force(&mut worker, &replaced, replaced.text().len(), 100);
        let syntax = lezer_syntax_utf16(&replaced).unwrap().unwrap();
        assert_eq!(syntax.language().name(), "replacement");
        assert!(std::ptr::eq(
            syntax.tree().root().node_type().unwrap(),
            syntax
                .language()
                .node_types()
                .find(|node| node.is_top())
                .unwrap()
        ));
        assert_eq!(snapshot(&replaced, &row), row["edited"]);
        let detached = effect(&replaced, vec![slot.reconfigure(Extension::default())]);
        assert_eq!(snapshot(&detached, &row), row["detached"]);
        assert!(worker.force(&detached, split, 100).unwrap().is_none());
        assert!(!worker.available(&detached, split).unwrap());
        assert_eq!(snapshot(&prefix, &row), row["partial"]);
        assert_eq!(snapshot(&state, &row), row["before"]);
    }
}

#[test]
fn publication_is_scoped_even_when_input_units_are_equal() {
    let row = fixtures().next().unwrap();
    let slot = Compartment::new();
    let language = lezer_language();
    let state = editor(&row, 0, slot.of(language.viewport_extension_utf16()));
    let mut worker = LezerUnitViewport::default();
    let split = at(&row, "split");
    assert!(worker.ensure(&state, split, 100).unwrap().1.is_some());
    let ticket = worker.publication_plan(&state).unwrap().unwrap();
    let replaced = effect(
        &state,
        vec![
            ticket.effects[0].clone(),
            slot.reconfigure(language.configure(None, None).viewport_extension_utf16()),
        ],
    );
    let detached = effect(&state, vec![slot.reconfigure(Extension::default())]);
    let reattached = effect(
        &detached,
        vec![slot.reconfigure(language.viewport_extension_utf16())],
    );
    let first = Text::from_lines(&[&state.text().to_units()[..1]]).unwrap();
    let edit = ChangeSet::of(state.text().len(), [Change::new(0..1, first)]).unwrap();
    assert!(!edit.is_empty());
    let edited = state.update(&edit, None).unwrap().state;
    for different_revision in [replaced, detached, reattached, edited] {
        assert_eq!(different_revision.text(), state.text());
        assert!(!worker.available(&different_revision, split).unwrap());
        assert!(
            worker
                .publication_plan(&different_revision)
                .unwrap()
                .is_none()
        );
        assert!(
            lezer_syntax_utf16(&ticket.clone().apply(&different_revision).unwrap().state)
                .unwrap()
                .is_none()
        );
    }
    assert!(worker.available(&state, split).unwrap());
    assert!(
        lezer_syntax_utf16(&ticket.apply(&state).unwrap().state)
            .unwrap()
            .is_some()
    );
}

#[test]
fn an_unread_tail_edit_retains_work_but_not_the_ready_tree() {
    let row = fixtures().next().unwrap();
    let split = at(&row, "split");
    let state = editor(&row, 0, lezer_language().viewport_extension_utf16());
    let mut worker = LezerUnitViewport::default();
    let prefix = force(&mut worker, &state, split, 100);
    let (from, to, insert): (usize, usize, Vec<u16>) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    let changes = ChangeSet::of(
        state.text().len(),
        [Change::new(from..to, Text::from_lines(&[&insert]).unwrap())],
    )
    .unwrap();
    let next = prefix.update(&changes, None).unwrap().state;
    assert!(!worker.available(&next, split).unwrap());
    let (rounds, ready) = worker.ensure(&next, split, 0).unwrap();
    assert_eq!(rounds, 0);
    let ready = ready.unwrap();
    assert_eq!(ready.text(), next.text());
    assert_eq!(rows(ready.tree()), row["staged"]);
    let old = lezer_syntax_utf16(&prefix).unwrap().unwrap();
    assert_eq!(old.text(), prefix.text());
    assert!(!Arc::ptr_eq(&old, &ready));

    let observed = ChangeSet::of(
        next.text().len(),
        [Change::new(
            split..split + 1,
            Text::from_lines(&[&[0xde01]]).unwrap(),
        )],
    )
    .unwrap();
    let edited = next.update(&observed, None).unwrap().state;
    assert!(worker.ensure(&edited, split, 0).unwrap().1.is_none());
    let finished = force(&mut worker, &edited, edited.text().len(), 100);
    assert_eq!(
        rows(lezer_syntax_utf16(&finished).unwrap().unwrap().tree()),
        row["edited"]["rows"]
    );
}

#[test]
fn stock_strict_worker_reports_an_error_beyond_the_edit_quota_and_recovers() {
    let row = fixtures()
        .find(|row| row["kind"] == "strict error")
        .unwrap();
    let offset = at(&row, "offset");
    let language = lezer_language().configure(Some(true), None);
    let malformed = document(&row);
    let repair = ChangeSet::of(
        malformed.len(),
        [Change::new(offset..offset + 1, Text::default())],
    )
    .unwrap();
    let valid = repair.apply(&malformed).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&valid),
        EditorSelection::single(0, 0),
        language.stock_viewport_extension_utf16(NonZeroUsize::MIN),
    )
    .unwrap();
    let good = lezer_syntax_utf16(&state).unwrap().unwrap();
    assert!(good.complete());

    let break_again = ChangeSet::of(
        valid.len(),
        [Change::new(
            offset..offset,
            Text::from_units(&[61]).unwrap(),
        )],
    )
    .unwrap();
    let invalid = state.update(&break_again, None).unwrap().state;
    assert_eq!(invalid.text(), &malformed);
    assert!(
        !lezer_syntax_utf16(&invalid)
            .unwrap()
            .is_some_and(|tree| tree.complete())
    );
    let mut worker = LezerUnitViewport::default();
    assert!(matches!(
        worker.ensure(&invalid, malformed.len(), 128),
        Err(LezerUnitViewportError::Parse(ParseError::UnexpectedToken { offset: at, .. })) if at == offset
    ));
    assert!(worker.publication_plan(&invalid).unwrap().is_none());
    let repaired = invalid.update(&repair, None).unwrap().state;
    let finished = force(&mut worker, &repaired, valid.len(), 128);
    let syntax = lezer_syntax_utf16(&finished).unwrap().unwrap();
    assert!(syntax.complete());
    assert_eq!(syntax.text(), &valid);
    assert_eq!(rows(syntax.tree()), rows(good.tree()));
    assert!(Arc::ptr_eq(
        &good,
        &lezer_syntax_utf16(&state).unwrap().unwrap()
    ));
}

#[test]
fn strict_live_error_cannot_replace_a_valid_staged_prefix() {
    let row = fixtures()
        .find(|row| row["kind"] == "strict error")
        .unwrap();
    let language = lezer_language().configure(Some(true), None);
    let state = editor(&row, 0, language.viewport_extension_utf16());
    let split = at(&row, "split");
    let len = state.text().len();
    let mut worker = LezerUnitViewport::default();
    let prefix = force(&mut worker, &state, split, 100);
    let syntax = lezer_syntax_utf16(&prefix).unwrap().unwrap();
    assert_eq!(rows(syntax.tree()), row["staged"]);
    let error = worker.force(&prefix, len, 100).err().unwrap();
    assert!(
        matches!(error, LezerUnitViewportError::Parse(ParseError::UnexpectedToken { offset, .. }) if offset == at(&row, "offset"))
    );
    assert_eq!(worker.ensure(&prefix, len, 0).err(), Some(error));
    assert!(!worker.available(&prefix, len).unwrap());
    assert!(worker.available(&prefix, split).unwrap());
    assert!(worker.publication_plan(&prefix).unwrap().is_none());
    assert!(Arc::ptr_eq(
        &syntax,
        &lezer_syntax_utf16(&prefix).unwrap().unwrap()
    ));
    assert!(lezer_syntax_utf16(&state).unwrap().is_none());

    let offset = at(&row, "offset");
    let change = ChangeSet::of(len, [Change::new(offset..offset + 1, Text::default())]).unwrap();
    let next = prefix.update(&change, None).unwrap().state;
    assert!(!worker.available(&next, split).unwrap());
    let repaired = force(&mut worker, &next, next.text().len(), 100);
    assert!(lezer_syntax_utf16(&repaired).unwrap().unwrap().complete());
}
