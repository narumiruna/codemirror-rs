use std::sync::Arc;

use codemirror_autocomplete::autocomplete::{
    brackets::utf16::{close_brackets, insert_bracket},
    utf16::{CompletionSource, completion_sources_at},
};
use codemirror_language::utf16::{
    BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
};
use codemirror_languages::{
    language::{
        go::{GoUnitViewport, GoUnitViewportError, go_syntax_utf16, utf16 as go},
        lezer::{
            LANGUAGE_DATA, LanguageFacet, LrUnitIndent, NodeProp, ParseError, SyntaxTree,
            UNIT_INDENT,
        },
    },
    language_data::{go_language, lezer_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData, Transaction as ByteTransaction,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn fixture(kind: &str) -> Value {
    include_str!("fixtures/go_unit_viewport.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["kind"] == kind)
        .unwrap()
}

fn at(row: &Value, key: &str) -> usize {
    serde_json::from_value(row[key].clone()).unwrap()
}

fn doc(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn editor(text: &Text, head: usize, extension: Extension) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(head, head),
        Extension::group([
            StateConfig::default().with_line_separator(&[58, 58]).into(),
            extension,
            close_brackets(),
        ]),
    )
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

fn sources(state: &EditorState, at: usize) -> Vec<CompletionSource> {
    completion_sources_at(state, at).unwrap()
}

fn snapshot(state: &EditorState, row: &Value) -> Value {
    let rows = go_syntax_utf16(state)
        .unwrap()
        .map_or_else(|| json!([]), |s| rows(s.tree()));
    let fold = foldable(state, state.text().line(3).unwrap().range).map(|r| [r.start, r.end]);
    let bracket = match_brackets(
        state,
        at(row, "open"),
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
    let quote = insert_bracket(state, &[34]).unwrap().map(|plan| {
        let changes: Value = serde_json::from_str(&plan.changes.to_json()).unwrap();
        json!([changes, plan.selection.unwrap().main().head()])
    });
    let probes: Vec<usize> = serde_json::from_value(row["completionProbes"].clone()).unwrap();
    let completion = probes
        .into_iter()
        .chain([state.text().len()])
        .map(|at| {
            sources(state, at)
                .iter()
                .enumerate()
                .filter_map(|(index, source)| {
                    let result = source(state, at, true).unwrap()?;
                    let options = if index == 0 {
                        json!("fixed")
                    } else {
                        json!(
                            result
                                .options
                                .iter()
                                .map(|o| (
                                    &o.label,
                                    String::from_utf16(o.kind.as_deref().unwrap()).unwrap()
                                ))
                                .collect::<Vec<_>>()
                        )
                    };
                    Some(json!([result.from, options]))
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    json!({"rows": rows, "fold": fold, "bracket": bracket, "indent": indent, "quote": quote, "completion": completion})
}

fn force(worker: &mut GoUnitViewport, state: &EditorState, upto: usize) -> EditorState {
    worker.force(state, upto, 1000).unwrap().unwrap().state
}

fn edit(state: &EditorState, row: &Value) -> ChangeSet {
    let (from, to, insert): (usize, usize, Vec<u16>) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    ChangeSet::of(
        state.text().len(),
        [Change::new(from..to, Text::from_lines(&[&insert]).unwrap())],
    )
    .unwrap()
}

#[test]
fn pinned_go_syntax_services_and_explicit_completion_follow_publication() {
    let row = fixture("syntax");
    let slot = Compartment::new();
    let state = editor(
        &doc(&row),
        at(&row, "head"),
        slot.of(Extension::group([
            go_language().viewport_extension_utf16(),
            go::go_extension(),
        ])),
    )
    .unwrap();
    let mut worker = GoUnitViewport::default();
    let split = at(&row, "split");
    let len = state.text().len();
    assert_eq!(state.text().to_units()[split], 0xde00);
    assert!(sources(&state, split).is_empty());
    assert_eq!(snapshot(&state, &row), row["before"]);
    assert!(worker.ensure(&state, len + 1, 100).unwrap().1.is_none());
    assert!(worker.ensure(&state, len, 1).unwrap().1.is_none());
    assert!(!worker.available(&state, split).unwrap());
    let staged = (0..100)
        .find_map(|_| {
            let (rounds, output) = worker.ensure(&state, split, 1).unwrap();
            assert!(rounds <= 1);
            output
        })
        .unwrap();
    assert_eq!(staged.parsed_to(), split);
    assert!(!staged.complete());
    assert!(staged.tree().root().range().end > split);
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
    let head = at(&row, "head");
    ticket.selection = Some(EditorSelection::single(head, head));
    let prefix = ticket.clone().apply(&state).unwrap().state;
    assert!(Arc::ptr_eq(
        &staged,
        &go_syntax_utf16(&prefix).unwrap().unwrap()
    ));
    assert_eq!(snapshot(&prefix, &row), row["partial"]);
    let stock = sources(&prefix, split);
    assert_eq!(stock.len(), 2);
    assert!(
        !stock[0](&state, split, true)
            .unwrap()
            .unwrap()
            .options
            .is_empty()
    );
    assert!(
        stock[1](&state, split, true)
            .unwrap()
            .unwrap()
            .options
            .is_empty()
    );
    assert!(GoUnitViewport::default().available(&prefix, split).unwrap());
    assert!(worker.force(&prefix, split, 0).unwrap().is_none());
    let query = at(&row, "query");
    let word = force(&mut worker, &prefix, query);
    assert_eq!(snapshot(&word, &row), row["word"]);
    assert!(!worker.available(&word, query + 1).unwrap());
    for source in &stock {
        assert!(source(&word, query, true).unwrap().is_some());
        assert!(source(&word, query + 1, true).unwrap().is_some());
    }
    let closed = force(&mut worker, &word, at(&row, "close"));
    assert_eq!(snapshot(&closed, &row), row["closed"]);
    let full = force(&mut worker, &closed, len);
    let syntax = go_syntax_utf16(&full).unwrap().unwrap();
    assert!(syntax.complete());
    assert_eq!(syntax.parsed_to(), len);
    assert_eq!(snapshot(&full, &row), row["full"]);
    assert!(Arc::ptr_eq(
        &syntax,
        &go_syntax_utf16(&ticket.clone().apply(&full).unwrap().state)
            .unwrap()
            .unwrap()
    ));

    let mut edit = TransactionPlan::new(edit(&full, &row));
    edit.effects.clone_from(&ticket.effects);
    let edited = edit.apply(&full).unwrap().state;
    assert!(go_syntax_utf16(&edited).unwrap().is_none());
    assert!(worker.publication_plan(&edited).unwrap().is_none());
    assert!(sources(&edited, query).is_empty());
    assert!(
        stock[1](&edited, query, true)
            .unwrap()
            .unwrap()
            .options
            .is_empty()
    );
    let edited = force(&mut worker, &edited, edited.text().len());
    assert_eq!(snapshot(&edited, &row), row["edited"]);
    let mut detach = TransactionPlan::new(ChangeSet::of(edited.text().len(), []).unwrap());
    detach.effects.push(slot.reconfigure(Extension::default()));
    let detached = detach.apply(&edited).unwrap().state;
    assert_eq!(snapshot(&detached, &row), row["detached"]);
    assert!(worker.ensure(&detached, split, 100).unwrap().1.is_none());
    assert!(!worker.available(&detached, split).unwrap());
    assert_eq!(snapshot(&prefix, &row), row["partial"]);
    assert_eq!(snapshot(&state, &row), row["before"]);
}

#[test]
fn an_unread_tail_edit_keeps_live_semicolon_context_but_not_staged_syntax() {
    let row = fixture("syntax");
    let state = editor(&doc(&row), 0, go_language().viewport_extension_utf16()).unwrap();
    let split = at(&row, "split");
    let mut worker = GoUnitViewport::default();
    let prefix = force(&mut worker, &state, split);
    let edited = prefix.update(&edit(&prefix, &row), None).unwrap().state;
    assert!(go_syntax_utf16(&edited).unwrap().is_none());
    assert!(!worker.available(&edited, split).unwrap());
    assert!(worker.publication_plan(&edited).unwrap().is_none());
    let (rounds, stage) = worker.ensure(&edited, split, 0).unwrap();
    assert_eq!(rounds, 0);
    let stage = stage.unwrap();
    let old = go_syntax_utf16(&prefix).unwrap().unwrap();
    assert!(!Arc::ptr_eq(&stage, &old));
    assert_eq!(stage.text(), edited.text());
    assert_eq!(rows(stage.tree()), rows(old.tree()));
    let finished = force(&mut worker, &edited, edited.text().len());
    assert_eq!(
        rows(go_syntax_utf16(&finished).unwrap().unwrap().tree()),
        row["edited"]["rows"]
    );

    let mut fresh = GoUnitViewport::default();
    let prefix = force(&mut fresh, &state, split);
    // The low half is beyond the requested coverage, but the live job read it.
    let observed = ChangeSet::of(
        prefix.text().len(),
        [Change::new(
            split..split + 1,
            Text::from_lines(&[&[0xde01]]).unwrap(),
        )],
    )
    .unwrap();
    let edited = prefix.update(&observed, None).unwrap().state;
    assert!(fresh.ensure(&edited, split, 0).unwrap().1.is_none());
}

#[test]
fn equal_text_does_not_adopt_tickets_from_another_revision_or_parser() {
    let row = fixture("syntax");
    let slot = Compartment::new();
    let stock = go_language();
    let state = editor(&doc(&row), 0, slot.of(stock.viewport_extension_utf16())).unwrap();
    let split = at(&row, "split");
    let mut worker = GoUnitViewport::default();
    worker.ensure(&state, split, 100).unwrap();
    let ticket = worker.publication_plan(&state).unwrap().unwrap();
    let apply = |state: &EditorState, extension| {
        let mut plan = ticket.clone();
        plan.effects.push(slot.reconfigure(extension));
        plan.apply(state).unwrap().state
    };
    let alternate = LanguageFacet::new(Some(LanguageData::default().with("probe", "custom Go")));
    let marker = NodeProp::new();
    let indent: LrUnitIndent = Arc::new(|_| Some(7));
    let configured = stock
        .configure(None, Some("replacement"))
        .with_node_props(&[
            LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(alternate.clone()))),
            marker.add(|row| row.is_top().then_some(42)),
            UNIT_INDENT.add(move |row| (row.name() == "Block").then(|| Some(indent.clone()))),
        ]);
    let replaced = apply(&state, configured.viewport_extension_utf16());
    let regions = stock.find_regions_utf16(&replaced).unwrap();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0], 0..state.text().len());
    assert!(
        !stock
            .is_active_at_utf16(&replaced, split, Assoc::After)
            .unwrap()
    );
    let probe = |state: &EditorState| {
        state
            .language_data_at::<&str>("probe", split, Assoc::After)
            .unwrap()
    };
    assert!(probe(&replaced).is_empty());
    assert!(sources(&state, split).is_empty());
    let detached = apply(&state, Extension::default());
    let reattached = apply(&detached, stock.viewport_extension_utf16());
    let displaced = apply(&state, lezer_language().viewport_extension_utf16());
    let same = ChangeSet::of(
        state.text().len(),
        [Change::new(
            0..1,
            Text::from_lines(&[&state.text().to_units()[..1]]).unwrap(),
        )],
    )
    .unwrap();
    let edited = state.update(&same, None).unwrap().state;
    for next in [&replaced, &detached, &reattached, &displaced, &edited] {
        assert_eq!(next.text(), state.text());
        assert!(!worker.available(next, split).unwrap());
        assert!(worker.publication_plan(next).unwrap().is_none());
        assert!(
            go_syntax_utf16(&ticket.clone().apply(next).unwrap().state)
                .unwrap()
                .is_none()
        );
    }
    assert!(worker.available(&state, split).unwrap());
    let full = force(&mut worker, &replaced, replaced.text().len());
    let syntax = go_syntax_utf16(&full).unwrap().unwrap();
    assert!(syntax.language() == &configured);
    assert_eq!(syntax.tree().root().prop(&marker), Some(&42));
    assert_eq!(probe(&full), ["custom Go"]);
    let cx = IndentContext::new(&full, IndentOptions::default()).unwrap();
    assert_eq!(
        get_indentation(&cx, full.text().line(4).unwrap().range.start).unwrap(),
        Some(7)
    );
    assert!(sources(&full, split).is_empty());
}

#[test]
fn strict_live_error_preserves_publication_and_sync_rejects_the_same_edit() {
    let row = fixture("strict error");
    let language = go_language().configure(Some(true), None);
    let malformed = doc(&row);
    let offset = at(&row, "offset");
    let repaired = ChangeSet::of(
        malformed.len(),
        [Change::new(offset..offset + 1, Text::default())],
    )
    .unwrap();
    let stop = at(&row, "stop");
    assert!(matches!(
        editor(&malformed, 0, language.utf16_extension()),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            _
        )))
    ));
    let state = editor(&malformed, 0, language.viewport_extension_utf16()).unwrap();
    let mut worker = GoUnitViewport::default();
    let cutoff = at(&row, "cutoff");
    let error = worker.force(&state, cutoff, 100).err().unwrap();
    assert!(
        matches!(error, GoUnitViewportError::Parse(ParseError::UnexpectedToken { offset, term: None, .. }) if offset == at(&row, "cutoffOffset"))
    );
    assert!(!worker.available(&state, cutoff).unwrap());
    assert!(go_syntax_utf16(&state).unwrap().is_none());
    // Rejecting a strict staged cutoff does not stop the job. A larger
    // cutoff can publish, with fewer rounds than a fresh parser needs.
    let mut cold = GoUnitViewport::default();
    let (cold_rounds, _) = cold.ensure(&state, stop, 100).unwrap();
    let (rounds, done) = worker.ensure(&state, stop, 100).unwrap();
    assert!(done.is_some());
    assert!(rounds < cold_rounds);
    let prefix = force(&mut worker, &state, stop);
    let syntax = go_syntax_utf16(&prefix).unwrap().unwrap();
    assert_eq!(rows(syntax.tree()), row["staged"]);
    let error = worker.force(&prefix, malformed.len(), 100).err().unwrap();
    assert!(
        matches!(error, GoUnitViewportError::Parse(ParseError::UnexpectedToken { offset: at, .. }) if at == offset)
    );
    assert!(worker.available(&prefix, stop).unwrap());
    assert!(!worker.available(&prefix, malformed.len()).unwrap());
    assert_eq!(
        worker.ensure(&prefix, malformed.len(), 0).err(),
        Some(error)
    );
    assert!(worker.publication_plan(&prefix).unwrap().is_none());
    assert!(Arc::ptr_eq(
        &syntax,
        &go_syntax_utf16(&prefix).unwrap().unwrap()
    ));

    let next = prefix.update(&repaired, None).unwrap().state;
    assert!(go_syntax_utf16(&next).unwrap().is_none());
    assert!(!worker.available(&next, stop).unwrap());
    let fixed = force(&mut worker, &next, next.text().len());
    assert!(go_syntax_utf16(&fixed).unwrap().unwrap().complete());
    let sync = editor(next.text(), 0, language.utf16_extension()).unwrap();
    let sync_syntax = go_syntax_utf16(&sync).unwrap().unwrap();
    let break_again = ChangeSet::of(
        sync.text().len(),
        [Change::new(
            offset..offset,
            Text::from_lines(&[&[41]]).unwrap(),
        )],
    )
    .unwrap();
    let result = sync.update(&break_again, None);
    assert!(
        matches!(result, Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: at, .. }))) if at == offset)
    );
    assert!(Arc::ptr_eq(
        &sync_syntax,
        &go_syntax_utf16(&sync).unwrap().unwrap()
    ));
    assert_eq!(sync.text(), next.text());
}
