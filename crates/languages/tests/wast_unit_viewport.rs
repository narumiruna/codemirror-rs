use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_autocomplete::autocomplete::brackets::utf16::{close_brackets, insert_bracket};
use codemirror_language::{
    lezer::SyntaxTree,
    utf16::{
        BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
    },
};
use codemirror_languages::{
    language::{
        LanguageData,
        lezer::{
            CLOSED_BY, LrUnitBracketHandle, LrUnitFold, LrUnitIndent, ParseError,
            UNIT_BRACKET_MATCHING_HANDLE, UNIT_FOLD, UNIT_INDENT,
        },
        wast::{
            UNIT_SUBLANGUAGES, WastDataFacet, WastSublanguageMode, WastUnitSublanguage,
            WastUnitViewport, WastUnitViewportError, wast_syntax_utf16,
        },
    },
    language_data::{json_language, wast_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, Transaction as ByteTransaction,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateEffect,
        StateField, Text, TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/wast_unit_viewport.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn at(row: &Value, key: &str) -> usize {
    serde_json::from_value(row[key].clone()).unwrap()
}

fn editor(row: &Value, extension: Extension) -> EditorState {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let head = at(row, "head");
    EditorState::new_with_extensions(
        TextInput::Text(&doc),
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

fn probes(row: &Value) -> Vec<usize> {
    serde_json::from_value(row["probes"].clone()).unwrap()
}

fn snapshot(state: &EditorState, row: &Value) -> Value {
    let syntax = wast_syntax_utf16(state).unwrap();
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
            hit.matched,
        ])
    });
    let cx = IndentContext::new(state, IndentOptions::default()).unwrap();
    let indent = probes(row)
        .into_iter()
        .map(|p| get_indentation(&cx, p).unwrap())
        .collect::<Vec<_>>();
    let quote = insert_bracket(state, &[34]).unwrap().map(|plan| {
        let changes: Value = serde_json::from_str(&plan.changes.to_json()).unwrap();
        json!([changes, plan.selection.unwrap().main().head()])
    });
    let head = at(row, "head");
    let data = [
        (head, Assoc::Before),
        (head, Assoc::After),
        (at(row, "split") + 2, Assoc::After),
    ]
    .map(|(at, side)| state.language_data_at::<&str>("scope", at, side).unwrap());
    json!({"rows": syntax_rows, "fold": fold, "bracket": bracket, "indent": indent, "quote": quote, "data": data})
}

fn update(state: &EditorState, effects: Vec<StateEffect>) -> EditorState {
    let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
    plan.effects = effects;
    plan.apply(state).unwrap().state
}

fn force(worker: &mut WastUnitViewport, state: &EditorState, upto: usize) -> EditorState {
    worker.force(state, upto, 100).unwrap().unwrap().state
}

#[test]
fn pinned_cutoff_and_services_follow_only_the_published_tree() {
    for row in fixtures().filter(|row| row["kind"] == "syntax") {
        let calls = Arc::new(AtomicUsize::new(0));
        let rule = WastUnitSublanguage::new(
            WastSublanguageMode::Extend,
            WastDataFacet::new(Some(LanguageData::default().with("scope", "string"))),
            {
                let calls = calls.clone();
                move |node, state| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    let range = node.range();
                    node.name() == "String"
                        && range.start == state.selection().main().head()
                        && state.text().slice_units(range, &[10]).unwrap()
                            == [34, 0xd83d, 0xde00, 92, 0xd800, 32, 110, 97, 109, 101, 34]
                }
            },
        );
        let language = wast_language()
            .configure(row["strict"].as_bool(), None)
            .with_node_props(&[
                UNIT_SUBLANGUAGES.add(move |row| row.is_top().then(|| vec![rule.clone()]))
            ]);
        let position = at(&row, "head");
        let observed = StateField::new(
            move |state| state.language_data_at::<&str>("scope", position, Assoc::After),
            move |_, tr| {
                tr.state()
                    .language_data_at::<&str>("scope", position, Assoc::After)
            },
        );
        let state = editor(
            &row,
            Extension::group([
                (&observed).into(),
                language.viewport_extension_utf16(),
                language.utf16_data(LanguageData::default().with("scope", "base")),
            ]),
        );
        assert!(wast_syntax_utf16(&state).unwrap().is_none());
        assert!(state.field(&observed).unwrap().unwrap().is_empty());
        let before = &row["before"];
        assert_eq!(snapshot(&state, &row), *before);
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        let mut worker = WastUnitViewport::default();
        let split = at(&row, "split");
        let len = state.text().len();
        assert_eq!(state.text().to_units()[split], 0xde00);
        assert!(worker.ensure(&state, len + 1, 100).unwrap().1.is_none());
        assert!(worker.ensure(&state, len, 1).unwrap().1.is_none());
        let staged = (0..100)
            .find_map(|_| {
                let (rounds, stage) = worker.ensure(&state, split, 1).unwrap();
                assert!(rounds <= 1);
                stage
            })
            .expect("the smaller cutoff is reached within the live budget");
        assert_eq!(staged.parsed_to(), split);
        assert!(!staged.complete());
        assert!(staged.tree().root().range().end > split);
        assert_eq!(staged.text(), state.text());
        assert_eq!(rows(staged.tree()), row["staged"]);
        assert!(worker.available(&state, split).unwrap());
        assert!(!worker.available(&state, split + 1).unwrap());
        assert!(!worker.available(&state, len).unwrap());
        assert_eq!(snapshot(&state, &row), *before);
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        let ticket = worker.publication_plan(&state).unwrap().unwrap();
        assert_eq!(
            ticket.annotations[0].get(ByteTransaction::add_to_history_annotation()),
            Some(&false)
        );
        let prefix = ticket.clone().apply(&state).unwrap().state;
        assert!(Arc::ptr_eq(
            &staged,
            &wast_syntax_utf16(&prefix).unwrap().unwrap()
        ));
        assert_eq!(
            prefix.field(&observed).unwrap().unwrap().as_slice(),
            ["string", "base"]
        );
        assert_eq!(snapshot(&prefix, &row), row["partial"]);
        assert!(
            WastUnitViewport::default()
                .available(&prefix, split)
                .unwrap()
        );
        assert!(worker.force(&prefix, split, 0).unwrap().is_none());

        let selected = prefix
            .update(
                &ChangeSet::of(len, []).unwrap(),
                Some(EditorSelection::single(position + 1, position + 1)),
            )
            .unwrap()
            .state;
        assert!(Arc::ptr_eq(
            &staged,
            &wast_syntax_utf16(&selected).unwrap().unwrap()
        ));
        assert_eq!(
            selected.field(&observed).unwrap().unwrap().as_slice(),
            ["base"]
        );
        assert_eq!(snapshot(&selected, &row)["data"], row["selectedData"]);

        let closed = force(&mut worker, &prefix, at(&row, "close"));
        assert_eq!(snapshot(&closed, &row), row["closed"]);
        let full = force(&mut worker, &closed, len);
        let syntax = wast_syntax_utf16(&full).unwrap().unwrap();
        assert!(!syntax.tree().has_incremental_state());
        assert!(syntax.complete());
        assert_eq!(syntax.parsed_to(), len);
        assert_eq!(snapshot(&full, &row), row["full"]);
        assert!(std::ptr::eq(
            syntax.tree().root().node_type().unwrap(),
            language.node_types().find(|row| row.is_top()).unwrap(),
        ));
        let older = ticket.apply(&full).unwrap().state;
        assert!(Arc::ptr_eq(
            &syntax,
            &wast_syntax_utf16(&older).unwrap().unwrap()
        ));
        assert_eq!(snapshot(&prefix, &row), row["partial"]);
        assert_eq!(snapshot(&state, &row), *before);
    }
}

#[test]
fn typed_wast_callbacks_use_published_rows() {
    let row = fixtures().next().unwrap();
    let fold: LrUnitFold = Arc::new(|node, _| Some(node.range().start + 3..node.range().end - 2));
    let indent: LrUnitIndent = Arc::new(|_| Some(13));
    let handle: LrUnitBracketHandle =
        Arc::new(|node| node.children().find(|child| child.name() == "Keyword"));
    let language = wast_language().with_node_props(&[
        UNIT_FOLD.add(move |row| row.is("App").then(|| Some(fold.clone()))),
        UNIT_INDENT.add(move |row| row.is("App").then(|| Some(indent.clone()))),
        CLOSED_BY.add(|row| row.is("App").then(|| vec!["App".to_owned()])),
        UNIT_BRACKET_MATCHING_HANDLE.add(move |row| row.is("App").then(|| Some(handle.clone()))),
    ]);
    let state = editor(
        &row,
        Extension::group([
            language.viewport_extension_utf16(),
            wast_language().utf16_extension(),
            json_language()
                .configure(Some(true), None)
                .utf16_extension(),
        ]),
    );
    let start = at(&row, "start");
    let close = at(&row, "close");
    let fold_line = state.text().line(2).unwrap().range;
    let query = |state: &EditorState| {
        let indent = IndentContext::new(state, IndentOptions::default()).unwrap();
        (
            foldable(state, fold_line.clone()),
            get_indentation(&indent, probes(&row)[0]).unwrap(),
            match_brackets(state, start + 1, Assoc::After, BracketConfig::default()).unwrap(),
        )
    };
    let mut worker = WastUnitViewport::default();
    assert_eq!(query(&state), (None, None, None));
    assert!(
        worker
            .ensure(&state, state.text().len(), 100)
            .unwrap()
            .1
            .is_some()
    );
    assert_eq!(query(&state), (None, None, None));
    let full = force(&mut worker, &state, state.text().len());
    let (fold, indent, bracket) = query(&full);
    assert_eq!(fold, Some(start + 3..close - 2));
    assert_eq!(indent, Some(13));
    let bracket = bracket.unwrap();
    assert!(bracket.matched);
    assert_eq!(bracket.start, start + 1..start + 7);
    let tail_start = state.text().line(6).unwrap().range.start;
    assert_eq!(bracket.end, Some(tail_start + 1..tail_start + 7));
}

#[test]
fn unread_tail_reuses_live_work_and_old_tickets_cannot_cross_revisions() {
    let row = fixtures().next().unwrap();
    let slot = Compartment::new();
    let language = wast_language();
    let state = editor(&row, slot.of(language.viewport_extension_utf16()));
    let split = at(&row, "split");
    let mut worker = WastUnitViewport::default();
    let (_, stage) = worker.ensure(&state, split, 100).unwrap();
    let stage = stage.unwrap();
    let ticket = worker.publication_plan(&state).unwrap().unwrap();
    let prefix = ticket.clone().apply(&state).unwrap().state;
    let (from, to, insert): (usize, usize, Vec<u16>) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    let edit = ChangeSet::of(
        state.text().len(),
        [Change::new(from..to, Text::from_lines(&[&insert]).unwrap())],
    )
    .unwrap();
    let new_plan = TransactionPlan {
        effects: ticket.effects.clone(),
        ..TransactionPlan::new(edit)
    };
    let edited = new_plan.apply(&prefix).unwrap().state;
    let replacement = slot.reconfigure(language.configure(None, None).viewport_extension_utf16());
    let replaced = update(&prefix, vec![ticket.effects[0].clone(), replacement]);
    let detached = update(&prefix, vec![slot.reconfigure(Extension::default())]);
    let reattached = update(
        &detached,
        vec![slot.reconfigure(language.viewport_extension_utf16())],
    );
    for current in [&edited, &replaced, &detached, &reattached] {
        assert!(wast_syntax_utf16(current).unwrap().is_none());
        assert!(!worker.available(current, split).unwrap());
        assert!(worker.publication_plan(current).unwrap().is_none());
        assert!(
            wast_syntax_utf16(&update(current, ticket.effects.clone()))
                .unwrap()
                .is_none()
        );
    }
    assert!(
        !wast_language()
            .is_active_at_utf16(&detached, split, Assoc::After)
            .unwrap()
    );
    assert!(worker.available(&prefix, split).unwrap());
    assert!(wast_syntax_utf16(&state).unwrap().is_none());
    assert!(Arc::ptr_eq(
        &stage,
        &wast_syntax_utf16(&prefix).unwrap().unwrap()
    ));

    let (rounds, new_stage) = worker.ensure(&edited, split, 0).unwrap();
    assert_eq!(rounds, 0);
    let new_stage = new_stage.expect("unread tail edit keeps enough live work to restage");
    assert!(!Arc::ptr_eq(&stage, &new_stage));
    assert_eq!(new_stage.text(), edited.text());
    assert_eq!(rows(new_stage.tree()), row["staged"]);
    let edit_inside_token = ChangeSet::of(
        edited.text().len(),
        [Change::new(
            split..split + 1,
            Text::from_lines(&[&[0xde01]]).unwrap(),
        )],
    )
    .unwrap();
    let observed_edit = edited.update(&edit_inside_token, None).unwrap().state;
    assert!(worker.ensure(&observed_edit, split, 0).unwrap().1.is_none());
    let repaired = force(&mut worker, &observed_edit, observed_edit.text().len());
    assert_eq!(
        rows(wast_syntax_utf16(&repaired).unwrap().unwrap().tree()),
        row["edited"]["rows"]
    );
    assert_eq!(stage.text(), prefix.text());
    assert_eq!(rows(stage.tree()), row["staged"]);
}

#[test]
fn strict_worker_errors_do_not_reject_an_edit_or_replace_a_published_prefix() {
    let row = fixtures().next().unwrap();
    let expected = fixtures().find(|row| row["kind"] == "strict edit").unwrap();
    let offset = at(&expected, "offset");
    let split = at(&row, "split");
    let strict = wast_language().configure(Some(true), None);
    let state = editor(&row, strict.viewport_extension_utf16());
    let sync = editor(&row, strict.utf16_extension());
    let sync_syntax = wast_syntax_utf16(&sync).unwrap().unwrap();
    let change = ChangeSet::of(
        state.text().len(),
        [Change::new(
            offset..offset,
            Text::from_lines(&[&[41]]).unwrap(),
        )],
    )
    .unwrap();
    let mut worker = WastUnitViewport::default();
    let prefix = force(&mut worker, &state, split);
    let edit = prefix.update(&change, None).unwrap().state;
    assert_eq!(edit.text().to_units()[offset], 41);
    assert!(wast_syntax_utf16(&edit).unwrap().is_none());
    assert!(matches!(sync.update(&change, None),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset: at, .. }))) if at == offset
    ));
    assert_eq!(sync.text(), state.text());
    assert_eq!(sync.selection(), state.selection());
    assert!(Arc::ptr_eq(
        &sync_syntax,
        &wast_syntax_utf16(&sync).unwrap().unwrap()
    ));

    let published = force(&mut worker, &edit, split);
    let syntax = wast_syntax_utf16(&published).unwrap().unwrap();
    assert_eq!(rows(syntax.tree()), expected["partial"]);
    let len = published.text().len();
    let error = worker.force(&published, len, 100).err().unwrap();
    assert!(
        matches!(error, WastUnitViewportError::Parse(ParseError::UnexpectedToken { offset: at, .. }) if at == offset)
    );
    assert_eq!(worker.ensure(&published, len, 0).err(), Some(error));
    assert!(!worker.available(&published, len).unwrap());
    assert!(worker.available(&published, split).unwrap());
    assert!(worker.publication_plan(&published).unwrap().is_none());
    assert!(Arc::ptr_eq(
        &syntax,
        &wast_syntax_utf16(&published).unwrap().unwrap()
    ));
    assert_eq!(published.text().to_units()[offset], 41);
    assert_eq!(prefix.text(), state.text());

    let repair = ChangeSet::of(len, [Change::new(offset..offset + 1, Text::default())]).unwrap();
    let repaired = published.update(&repair, None).unwrap().state;
    let full = force(&mut worker, &repaired, repaired.text().len());
    assert_eq!(full.text(), state.text());
    assert!(wast_syntax_utf16(&full).unwrap().unwrap().complete());
}
