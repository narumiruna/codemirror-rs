//! Pinned editor replay for deleting and restoring a parameter default.
//! Regenerate with `fixtures/python_missing_parameter_default.mjs` and the pinned archives.

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Text, Transaction,
    autocomplete::session::SourceResult,
    language::{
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

#[test]
fn missing_parameter_default_keeps_function_scope_and_later_syntax() {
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
    let mut state = EditorState::new("");
    for line in include_str!("fixtures/python_missing_parameter_default.jsonl").lines() {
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
        let fresh = PythonDocument::parse(state.text().clone());
        for doc in [attached, &fresh] {
            let nodes: Vec<_> = doc
                .nodes()
                .map(|node| (node.name(), node.range().start, node.range().end))
                .collect();
            assert_eq!(json!(nodes), row["nodes"], "{name}: syntax tree");
            assert_eq!(
                doc.is_recovered(),
                name.ends_with(": delete default"),
                "{name}"
            );
            if row["change"].is_array() {
                assert_eq!(doc.reuse_stats(), ReuseStats::default(), "{name}");
            }
        }
        for query in row["completions"].as_array().unwrap() {
            let at = query[0].as_u64().unwrap() as usize;
            let expected = json!([query[1], query[2]]);
            let sources =
                state.language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::Before);
            let [local, _global] = sources.as_slice() else {
                panic!("expected local and global Python completion sources");
            };
            assert_eq!(
                completion(local(&state, at, false)),
                expected,
                "{name}: attached at {at}"
            );
            assert_eq!(
                completion(local_completion_source(&fresh, at, false)),
                expected,
                "{name}: fresh at {at}"
            );
        }
    }
}

#[test]
fn other_parameter_errors_keep_prefix_fallback() {
    const PREFIX: &str = "root = 1\n";
    for suffix in [
        "def run(arg=?, tail=root):\n    return tail\nlast = root\n",
        "def run(arg=, tail=):\n    return tail\nlast = root\n",
        "def run(arg=):\n    return arg\nlast = ?\n",
        "def run(arg: , tail=root):\n    return tail\nlast = root\n",
        "fn = lambda arg=, tail=root: tail\nlast = root\n",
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
