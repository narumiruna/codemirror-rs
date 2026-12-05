use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, Transaction,
    language::sql::{NativeSqlSchemaExtension, SqlDialect, SqlNamespace, SqlNode, SqlSchemaConfig},
    language_data::{
        CatalogLanguageExt, LANGUAGES, LanguageDescription, NativeLanguage, NativeSyntax,
        SqlCompletionSource, attached_language_snapshot,
    },
};
use serde_json::{Value, json};

fn append_tree(node: SqlNode<'_>, depth: usize, tree: &mut Vec<Value>) {
    let range = node.range();
    tree.push(json!([depth, node.kind().name(), range.start, range.end]));
    for child in node.children() {
        append_tree(child, depth + 1, tree);
    }
}

fn snapshot(state: &EditorState, dialect: SqlDialect, cursors: [usize; 2], select: usize) -> Value {
    let active = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Sql(doc) = active.syntax() else {
        panic!("expected catalog SQL syntax");
    };
    let mut tree = Vec::new();
    append_tree(doc.root(), 0, &mut tree);
    let schema = NativeSqlSchemaExtension::source_for(state, dialect).unwrap();
    let completions = cursors.map(|pos| {
        let [keywords]: [SqlCompletionSource; 1] = state
            .language_data_at("autocomplete", pos, Assoc::Before)
            .try_into()
            .unwrap_or_else(|_| panic!("expected the catalog keyword source"));
        let keywords = keywords(state, pos, false).unwrap();
        assert!(
            keywords
                .options
                .iter()
                .any(|item| item.label == "select" && item.boost == -1)
        );
        let result = schema.complete(doc, pos, false).unwrap();
        let options: Vec<_> = result
            .options
            .iter()
            .map(|item| json!([item.label, item.kind, item.insert]))
            .collect();
        json!([result.from, result.to, options])
    });
    let mut expansions = Vec::new();
    let mut selection = select..select;
    while let Some(next) = doc.parent_selection(selection) {
        expansions.push([next.start, next.end]);
        selection = next;
    }
    json!({"tree": tree, "completions": completions, "expansions": expansions})
}

fn change(state: &mut EditorState, change: Change) {
    state
        .update(Transaction::new(ChangeSet::single(change).unwrap()))
        .unwrap();
}

#[test]
fn stock_sql_keeps_a_single_path_through_a_missing_leading_name() {
    let schema = SqlNamespace::Namespaces(vec![
        (
            "users".into(),
            SqlNamespace::Completions(vec!["id".into(), "full name".into()]),
        ),
        (
            "other".into(),
            SqlNamespace::Completions(vec!["other_id".into()]),
        ),
    ]);
    for row in include_str!("fixtures/sql_missing_leading_name.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let name = case["name"].as_str().unwrap();
        let dialect = SqlDialect::from_export(case["dialect"].as_str().unwrap()).unwrap();
        let entry = LanguageDescription::match_name(LANGUAGES, name, false).unwrap();
        let load = entry.catalog_support_load().unwrap();
        let Poll::Ready(Ok(support)) =
            pin!(load.load()).poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("expected catalog SQL support for {name}");
        };
        assert_eq!(support.language(), NativeLanguage::Sql(dialect));
        let extensions = Extension::group([
            support.extension().unwrap(),
            NativeSqlSchemaExtension::new(
                dialect,
                SqlSchemaConfig {
                    schema: Some(&schema),
                    ..Default::default()
                },
            )
            .extension(),
        ]);
        let original = case["beforeSource"].as_str().unwrap();
        let insert = case["insert"].as_str().unwrap();
        let at: usize = serde_json::from_value(case["editAt"].clone()).unwrap();
        let select: usize = serde_json::from_value(case["select"].clone()).unwrap();
        let cursors: [usize; 2] = serde_json::from_value(case["cursors"].clone()).unwrap();
        let mut state = EditorState::with_extensions(original, extensions.clone()).unwrap();
        assert_eq!(
            snapshot(&state, dialect, cursors, select),
            case["before"],
            "{name} before edit"
        );
        change(&mut state, Change::new(at..at, insert));
        let moved = cursors.map(|pos| if pos > at { pos + insert.len() } else { pos });
        let after = snapshot(&state, dialect, moved, select + insert.len());
        assert_eq!(after, case["after"], "{name} after edit");
        let fresh = EditorState::with_extensions(state.text().as_str(), extensions).unwrap();
        assert_eq!(
            snapshot(&fresh, dialect, moved, select + insert.len()),
            after,
            "{name} fresh parse"
        );
        change(&mut state, Change::new(at..at + insert.len(), ""));
        assert_eq!(state.text().as_str(), original);
        assert_eq!(
            snapshot(&state, dialect, cursors, select),
            case["before"],
            "{name} after repair"
        );
    }
}
