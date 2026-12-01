//! A missing Go selector field leaves its call and later syntax available to editor services.

use std::num::NonZeroUsize;

use codemirror_rs::{
    Assoc, Change, ChangeSet, ConfigurationError, EditError, EditorState, Extension, TAB_SIZE,
    Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle,
        fold::foldable_in_state,
        get_indentation,
        lezer::{ParseError, ReuseStats},
    },
    language_data::{
        GoCompletionSource, NativeSyntax, attached_language_snapshot, go_extension, go_language,
    },
};
use serde_json::{Value, json};

fn open(source: &str) -> EditorState {
    EditorState::with_extensions(
        source,
        Extension::group([
            go_extension(),
            TAB_SIZE.of(NonZeroUsize::new(8).unwrap()),
            INDENT_UNIT.of(IndentStyle::parse("    ").unwrap()),
        ]),
    )
    .unwrap()
}

#[test]
fn one_missing_go_selector_field_matches_the_pinned_editor() {
    let mut state = open("");
    for line in include_str!("fixtures/go_missing_selector_field.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let missing = if let Some(source) = row["source"].as_str() {
            state = open(source);
            false
        } else {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(row["change"].clone()).unwrap();
            let missing = insert.is_empty();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            missing
        };
        check(&state, &row, missing, "edited");
        check(&open(state.text().as_str()), &row, missing, "fresh");
    }
}

#[test]
fn strict_go_editor_rejects_missing_selector_without_changing_the_document() {
    let source = "// 😀\r\nfunc f() { for k := range keys { foo(k.field) } }";
    let strict = go_language().configure(Some(true), None);
    let mut state = EditorState::with_extensions(source, strict.extension()).unwrap();
    let from = source.find("field").unwrap();
    let changes = ChangeSet::single(Change::new(from..from + "field".len(), "")).unwrap();
    assert!(matches!(
        state.update(Transaction::new(changes)),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. }
        ))) if offset == from
    ));
    assert_eq!(state.text().as_str(), source);
}

fn check(state: &EditorState, row: &Value, missing: bool, phase: &str) {
    let name = row["name"].as_str().unwrap();
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Go(doc) = snapshot.syntax() else {
        panic!("expected Go syntax");
    };
    assert_eq!(doc.is_recovered(), missing, "{name} ({phase})");
    let mut nodes = Vec::new();
    let mut pending = vec![(0, doc.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        nodes.push(json!([
            depth,
            node.term(),
            node.node_type().name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    if missing {
        assert_eq!(doc.reuse_stats(), ReuseStats::default(), "{name} ({phase})");
    }
    assert_eq!(json!(nodes), row["nodes"], "{name} ({phase}): typed nodes");

    let mut indentation = vec![];
    let mut folds = vec![];
    for number in 1..=doc.syntax_lines().line_count() {
        let range = doc.syntax_lines().line(number).unwrap().range;
        let indent = get_indentation(state, range.start, IndentOptions::default(), None).unwrap();
        indentation.push(json!([range.start, indent]));
        if let Some(fold) = foldable_in_state(state, range.start, range.end) {
            folds.push(json!([range.start, range.end, fold.start, fold.end]));
        }
    }
    assert_eq!(json!(indentation), row["indentation"], "{name} ({phase})");
    assert_eq!(json!(folds), row["folds"], "{name} ({phase})");

    for expected in row["completions"].as_array().unwrap() {
        let pos = serde_json::from_value(expected[0].clone()).unwrap();
        let [fixed, local]: [GoCompletionSource; 2] = state
            .language_data_at("autocomplete", pos, Assoc::Before)
            .try_into()
            .unwrap();
        let fixed = fixed(state, pos, true).map(|result| result.from);
        let local = local(state, pos, true).map(|result| {
            let options: Vec<_> = result
                .options
                .iter()
                .map(|item| (&item.label, &item.kind))
                .collect();
            json!([result.from, options])
        });
        assert_eq!(json!([pos, fixed, local]), *expected, "{name} ({phase})");
    }
}
