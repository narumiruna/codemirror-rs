//! Pinned editor replay for deleting and restoring the colon of a class header.
//! Regenerate with `fixtures/python_missing_class_colon.mjs` and the pinned archives.

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Text, Transaction,
    autocomplete::session::SourceResult,
    language::{
        fold::foldable_in_state,
        lezer::ReuseStats,
        python::{PythonDocument, local_completion_source},
    },
    language_data::{
        CatalogLanguageExt as _, LANGUAGES, LanguageDescription, NativeSyntax,
        ScriptCompletionSource, attached_language_snapshot,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};
use std::ops::Range;

fn completion(result: Option<SourceResult>) -> Value {
    result.map_or(Value::Null, |result| {
        let options: Vec<_> = result
            .options
            .iter()
            .map(|item| (&item.label, &item.kind))
            .collect();
        json!([result.from, options])
    })
}

fn folds(text: &Text, query: impl Fn(usize, usize) -> Option<Range<usize>>) -> Value {
    let ranges: Vec<_> = (1..=text.line_count())
        .filter_map(|i| {
            let line = text.line(i).unwrap().range;
            let fold = query(line.start, line.end)?;
            Some([line.start, fold.start, fold.end])
        })
        .collect();
    json!(ranges)
}

#[test]
fn missing_class_colon_keeps_the_indented_body_and_scope() {
    let python = LanguageDescription::match_name(LANGUAGES, "Python", false)
        .unwrap()
        .catalog_support_load()
        .unwrap()
        .load()
        .now_or_never()
        .unwrap()
        .unwrap()
        .extension()
        .unwrap();
    let mut state = EditorState::with_extensions("", python.clone()).unwrap();
    for line in include_str!("fixtures/python_missing_class_colon.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        if let Some(source) = row["source"].as_str() {
            state = EditorState::with_extensions(source, python.clone()).unwrap();
        } else {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(row["change"].clone()).unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            state.update(Transaction::new(changes)).unwrap();
        }
        let snapshot = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Python(attached) = snapshot.syntax() else {
            panic!("expected attached Python syntax");
        };
        let text = state.text();
        let fresh = PythonDocument::parse(text.clone());
        for doc in [attached, &fresh] {
            let nodes: Vec<_> = doc
                .nodes()
                .map(|node| (node.name(), node.range().start, node.range().end))
                .collect();
            assert_eq!(json!(nodes), row["nodes"], "{name}: syntax tree");
            assert_eq!(
                doc.is_recovered(),
                name.ends_with(": delete colon"),
                "{name}"
            );
            if row["change"].is_array() {
                assert_eq!(doc.reuse_stats(), ReuseStats::default(), "{name}");
            }
        }
        assert_eq!(
            folds(text, |start, end| foldable_in_state(&state, start, end)),
            row["folds"],
            "{name}: attached folds"
        );
        assert_eq!(
            folds(text, |start, end| fresh.foldable(start, end)),
            row["folds"],
            "{name}: fresh folds"
        );
        for query in row["completions"].as_array().unwrap() {
            let at = query[0].as_u64().unwrap() as usize;
            let sources =
                state.language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::Before);
            let [local, _global] = sources.as_slice() else {
                panic!("expected local and global Python completion sources");
            };
            assert_eq!(
                completion(local(&state, at, false)),
                query[1],
                "{name}: attached completion at {at}"
            );
            assert_eq!(
                completion(local_completion_source(&fresh, at, false)),
                query[1],
                "{name}: fresh completion at {at}"
            );
        }
    }
}

#[test]
fn class_headers_without_a_single_missing_colon_keep_prefix_fallback() {
    const PREFIX: &str = "root = 1\n";
    for suffix in [
        "class Example(Base)\ntail = root\n", // No indented body.
        "class Example(Base)\n",              // No body at EOF.
        "class Example(Base) pass\n",         // No newline at the missing colon.
        "class Example(Base)\n    field =\n", // An additional missing value.
        "class Example(Base)\n    pass\n?\n", // A later error outside the class.
        "class Example\n    field = root\n    def run(self):\n        return root\ntail = root\n", // Ambiguous base list.
    ] {
        let source = format!("{PREFIX}{suffix}");
        let doc = PythonDocument::parse(Text::new(source.as_str()));
        assert!(doc.is_recovered(), "{suffix:?}");
        assert_eq!(
            doc.root()
                .children()
                .map(|node| (node.name(), node.range()))
                .collect::<Vec<_>>(),
            [("AssignStatement", 0..8), ("⚠", PREFIX.len()..source.len())],
            "{suffix:?}"
        );
    }
}
