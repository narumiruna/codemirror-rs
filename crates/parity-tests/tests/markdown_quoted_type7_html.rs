use codemirror_rs::{
    Change, ChangeSet, EditorState, Transaction,
    language::{
        fold::foldable_in_state,
        markdown::{
            MarkdownDialect, MarkdownParserConfig, markdown_snapshot, markdown_with_parser,
        },
    },
    language_data::NativeSyntax,
};
use serde_json::{Value, json};

fn snapshot(state: &EditorState) -> [Value; 3] {
    let snapshot = markdown_snapshot(state).unwrap();
    let NativeSyntax::Markdown(doc) = snapshot.syntax() else {
        panic!("expected Markdown syntax");
    };
    let nodes = doc
        .nodes()
        .map(|node| {
            let range = node.range();
            json!([node.kind().name(), range.start, range.end])
        })
        .collect::<Vec<_>>();
    let regions = doc
        .mounts(|_| None)
        .flat_map(|mount| mount.source_ranges().collect::<Vec<_>>())
        .map(|range| [range.start, range.end])
        .collect::<Vec<_>>();
    let folds = (1..=state.text().line_count())
        .map(|number| {
            let line = state.text().line(number).unwrap();
            foldable_in_state(state, line.range.start, line.range.end)
                .map(|range| [range.start, range.end])
        })
        .collect::<Vec<_>>();
    [json!(nodes), json!(regions), json!(folds)]
}

#[test]
fn pinned_tag_only_html_across_blank_quote_lines() {
    let mut rows = include_str!("fixtures/markdown_quoted_type7_html.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 6);
    for pin in packages {
        let expected = ["packages", "referenceDependencies"]
            .into_iter()
            .flat_map(|category| manifest[category].as_array().unwrap())
            .find(|expected| expected["name"] == pin["name"])
            .unwrap();
        for key in ["version", "integrity", "commit"] {
            assert_eq!(pin[key], expected[key], "{}: {key}", pin["name"]);
        }
    }

    let mut state = EditorState::new("");
    let mut differences = Vec::new();
    for row in rows {
        let source = row["source"].as_str().unwrap();
        let name = row["name"].as_str().unwrap();
        let base = if row["extended"].as_bool().unwrap() {
            MarkdownDialect::Extended
        } else {
            MarkdownDialect::CommonMark
        };
        let fresh = EditorState::with_extensions(
            source,
            markdown_with_parser(
                Default::default(),
                MarkdownParserConfig {
                    base,
                    ..Default::default()
                },
            ),
        )
        .unwrap();
        if row["edit"].is_null() {
            state = fresh;
        } else {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(row["edit"].clone()).unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            assert_eq!(snapshot(&state), snapshot(&fresh), "{name}: fresh parse");
        }
        assert_eq!(state.text().as_str(), source, "{name}: original bytes");
        for (key, actual) in ["nodes", "regions", "folds"]
            .into_iter()
            .zip(snapshot(&state))
        {
            if row[key] != actual {
                differences.push(format!(
                    "{name}: {key}\n  expected {}\n  actual   {actual}",
                    row[key]
                ));
            }
        }
    }
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));
}
