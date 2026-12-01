use codemirror_rs::{
    EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language::{
        HighlightSpan,
        lezer::SyntaxNode,
        markdown::{
            MarkdownCodeLanguages, MarkdownNode, MarkdownParserConfig, markdown_snapshot,
            markdown_with_parser,
        },
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{NativeLanguage, NativeSyntax},
};
use serde_json::{Value, json};
use std::sync::Arc;

fn collect_markdown(node: &MarkdownNode, nodes: &mut Vec<Value>) {
    nodes.push(json!([
        node.kind().name(),
        node.range().start,
        node.range().end
    ]));
    for child in node.children() {
        collect_markdown(child, nodes);
    }
}

fn collect_lr(node: SyntaxNode<'_>, nodes: &mut Vec<Value>) {
    nodes.push(json!([node.name(), node.range().start, node.range().end]));
    for child in node.children() {
        collect_lr(child, nodes);
    }
}

fn comments<'a>(spans: impl IntoIterator<Item = HighlightSpan<'a>>) -> Vec<[usize; 2]> {
    spans
        .into_iter()
        .filter(|span| span.tags.iter().any(|tag| tag.name() == "lineComment"))
        .map(|span| [span.range.start, span.range.end])
        .collect()
}

fn yaml(name: &str) -> Option<NativeLanguage> {
    (name == "yaml").then_some(NativeLanguage::Yaml)
}

#[test]
fn mounts_keep_original_ranges_and_comment_bytes_in_structured_text() {
    let frontmatter =
        YamlFrontmatterLanguage::new(NativeLanguage::Yaml).state_field(Extension::default());
    let markdown = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Resolve(Arc::new(yaml))),
            ..Default::default()
        },
    );
    for row in include_str!("fixtures/mounted_explicit_text_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let is_markdown = row["mode"] == "markdown";
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let separator = row["separator"].as_str().unwrap();
        let extensions = Extension::group([
            LINE_SEPARATOR.of(separator.into()),
            if is_markdown {
                markdown.clone()
            } else {
                frontmatter.extension()
            },
        ]);
        let check = |state: &EditorState, phase: &str| {
            let range = 0..state.text().len();
            let mut nodes = Vec::new();
            let (mounts, marks) = if is_markdown {
                let snapshot = markdown_snapshot(state).unwrap();
                let NativeSyntax::Markdown(doc) = snapshot.syntax() else {
                    panic!("expected Markdown");
                };
                collect_markdown(doc.root(), &mut nodes);
                let mounts: Vec<_> = doc
                    .mounts(yaml)
                    .map(|mount| mount.source_ranges().map(|r| [r.start, r.end]).collect())
                    .collect();
                (mounts, comments(snapshot.highlights(range).unwrap()))
            } else {
                let snapshot = state.context().field(&frontmatter).unwrap().unwrap();
                let doc = snapshot.as_ref().as_ref().unwrap();
                collect_lr(doc.wrapper_tree().unwrap().root(), &mut nodes);
                let yaml = doc.frontmatter().unwrap().yaml().root().range();
                let body = doc.body_range();
                (
                    vec![vec![[yaml.start, yaml.end]], vec![[body.start, body.end]]],
                    comments(doc.highlights(range).unwrap()),
                )
            };
            assert_eq!(
                json!({"nodes": nodes, "mounts": mounts, "comments": marks}),
                row[phase],
                "{} {phase}",
                row["name"]
            );
        };
        let check_edit = |mut state: EditorState| {
            let retained = state.clone();
            check(&state, "before");
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(row["edit"].clone()).unwrap();
            state
                .update(Transaction::new(
                    state.changes([(from..to, insert)]).unwrap(),
                ))
                .unwrap();
            check(&state, "after");
            check(&retained, "before");
        };
        check_edit(
            EditorState::create_from_text(Text::from_lines(&lines), None, extensions.clone())
                .unwrap(),
        );
        check_edit(EditorState::create(lines.join(separator), None, extensions).unwrap());
    }
}
