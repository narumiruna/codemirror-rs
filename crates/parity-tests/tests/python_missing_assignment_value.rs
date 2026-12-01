//! Pinned editor replay for deleting an assignment value and typing it back.
//! Regenerate with `fixtures/python_missing_assignment_value.mjs`.

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Text, Transaction,
    autocomplete::session::SourceResult,
    language::{fold::foldable_in_state, lezer::ReuseStats, python::PythonDocument},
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

fn folds(text: &Text, query: impl Fn(usize, usize) -> Option<std::ops::Range<usize>>) -> Value {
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
fn missing_assignment_value_keeps_completion_and_folds_during_edits() {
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
    for line in include_str!("fixtures/python_missing_assignment_value.jsonl").lines() {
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
        let NativeSyntax::Python(doc) = snapshot.syntax() else {
            panic!("expected attached Python syntax");
        };
        for query in row["completions"].as_array().unwrap() {
            let at = query[0].as_u64().unwrap() as usize;
            let explicit = query[1].as_bool().unwrap();
            let sources =
                state.language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::Before);
            let [local, _global] = sources.as_slice() else {
                panic!("expected local and global Python completion sources");
            };
            assert_eq!(
                completion(local(&state, at, explicit)),
                query[2],
                "{name}: completion at {at}"
            );
        }
        let text = state.text();
        let fresh = PythonDocument::parse(text.clone());
        assert_eq!(
            folds(text, |start, end| foldable_in_state(&state, start, end)),
            row["folds"],
            "{name}: folds in state"
        );
        assert_eq!(
            folds(text, |start, end| fresh.foldable(start, end)),
            row["folds"],
            "{name}: folds in fresh tree"
        );
        for doc in [doc, &fresh] {
            let nodes = doc
                .nodes()
                .map(|node| (node.name(), node.range().start, node.range().end))
                .collect::<Vec<_>>();
            assert_eq!(json!(nodes), row["nodes"], "{name}: syntax tree");
            assert_eq!(
                doc.is_recovered(),
                row["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|node| node[0] == "⚠"),
                "{name}"
            );
            if doc.is_recovered() || name.ends_with(": restore value") {
                assert_eq!(doc.reuse_stats(), ReuseStats::default(), "{name}");
            }
        }
    }
}

#[test]
fn recovery_keeps_the_prefix_fallback_for_other_errors() {
    const PREFIX: &str = "root = 1\n";
    for suffix in [
        "broken +=\nlater = 2\n",         // UpdateStatement, not an assignment.
        "broken = 1 +\nlater = 2\n",      // The assignment already has a value.
        "broken = ?\nlater = 2\n",        // Recovery would have to delete a token.
        "broken =\nlater = 2\n?\n",       // A second error after the assignment.
        "broken =\nother =\nlater = 2\n", // Two missing values, not one.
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
