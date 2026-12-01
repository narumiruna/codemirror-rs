use codemirror_rs::{
    EditorState,
    language::markdown::{
        MarkdownDialect, MarkdownNodeKind, MarkdownParserConfig, markdown_snapshot,
        markdown_with_parser,
    },
    language_data::{NativeLanguage, NativeSyntax, json_language},
};
use serde_json::{Value, json};

#[test]
fn pinned_indented_code_blank_line_projection() {
    let mut rows = include_str!("fixtures/markdown_indented_code_blank_lines.jsonl").lines();
    let header: Value = serde_json::from_str(rows.next().unwrap()).unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for (category, name) in [
        ("packages", "@codemirror/lang-markdown"),
        ("referenceDependencies", "@lezer/markdown"),
        ("packages", "@codemirror/lang-json"),
        ("referenceDependencies", "@lezer/json"),
    ] {
        let pinned = manifest[category]
            .as_array()
            .unwrap()
            .iter()
            .find(|pin| pin["name"] == name)
            .unwrap();
        let captured = packages.iter().find(|pin| pin["name"] == name).unwrap();
        for key in ["version", "integrity", "commit"] {
            assert_eq!(captured[key], pinned[key], "{name}: {key}");
        }
    }

    for row in rows {
        let row: Value = serde_json::from_str(row).unwrap();
        let base = match row["dialect"].as_str().unwrap() {
            "commonmark" => MarkdownDialect::CommonMark,
            "extended" => MarkdownDialect::Extended,
            unknown => panic!("unknown Markdown dialect: {unknown}"),
        };
        let state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            markdown_with_parser(
                Default::default(),
                MarkdownParserConfig {
                    base,
                    default_code_language: Some(NativeLanguage::Json),
                    ..Default::default()
                },
            ),
        )
        .unwrap();
        let snapshot = markdown_snapshot(&state).unwrap();
        let NativeSyntax::Markdown(doc) = snapshot.syntax() else {
            panic!("expected Markdown syntax");
        };
        let nodes = doc
            .nodes()
            .filter(|node| {
                matches!(
                    node.kind(),
                    MarkdownNodeKind::CodeBlock | MarkdownNodeKind::CodeText
                )
            })
            .map(|node| {
                let range = node.range();
                json!([node.kind().name(), range.start, range.end])
            })
            .collect::<Vec<_>>();
        let regions = json_language()
            .find_regions(&state)
            .into_iter()
            .map(|range| [range.start, range.end])
            .collect::<Vec<_>>();
        assert_eq!(
            (json!(nodes), json!(regions)),
            (row["nodes"].clone(), row["regions"].clone()),
            "{}: CodeBlock/CodeText and mounted JSON ranges",
            row["name"]
        );
    }
}
