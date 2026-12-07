use codemirror_languages::{
    language::{
        lezer::SyntaxNode,
        markdown::MarkdownNode,
        yaml::{
            YamlNode,
            frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
        },
    },
    language_data::{NativeLanguage, NativeSyntax},
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn verify(doc: &YamlFrontmatterDocument, expected: &Value) {
    fn yaml(node: &YamlNode, origin: usize, depth: usize, rows: &mut Vec<Value>) {
        let r = node.range();
        rows.push(json!([
            depth,
            node.kind().name(),
            origin + r.start,
            origin + r.end
        ]));
        for child in node.children() {
            yaml(child, origin, depth + 1, rows);
        }
    }
    fn markdown(node: &MarkdownNode, origin: usize, depth: usize, rows: &mut Vec<Value>) {
        let r = node.range();
        rows.push(json!([
            depth,
            node.kind().name(),
            origin + r.start,
            origin + r.end
        ]));
        for child in node.children() {
            markdown(child, origin, depth + 1, rows);
        }
    }
    fn outer(
        node: SyntaxNode<'_>,
        doc: &YamlFrontmatterDocument,
        depth: usize,
        rows: &mut Vec<Value>,
    ) {
        match node.name() {
            "Body" => {
                let origin = doc.body_range().start;
                match doc.body() {
                    NativeSyntax::Yaml(y) => yaml(y.root(), origin, depth, rows),
                    NativeSyntax::Markdown(m) => markdown(m.root(), origin, depth, rows),
                    _ => unreachable!(),
                }
            }
            "FrontmatterContent" => yaml(doc.frontmatter().unwrap().yaml().root(), 0, depth, rows),
            _ => {
                let r = node.range();
                rows.push(json!([depth, node.name(), r.start, r.end]));
                for child in node.children() {
                    outer(child, doc, depth + 1, rows);
                }
            }
        }
    }
    let mut nodes = vec![];
    outer(doc.wrapper_tree().unwrap().root(), doc, 0, &mut nodes);
    assert_eq!(json!(nodes), expected["nodes"], "{:?}", doc.text());
    for probe in expected["folds"].as_array().unwrap() {
        let (from, to, fold): (usize, usize, Option<[usize; 2]>) =
            serde_json::from_value(probe.clone()).unwrap();
        assert_eq!(
            doc.foldable(from, to).map(|r| [r.start, r.end]),
            fold,
            "fold {from}..{to}"
        );
    }
    for probe in expected["indent"].as_array().unwrap() {
        let (at, column): (usize, Option<usize>) = serde_json::from_value(probe.clone()).unwrap();
        assert_eq!(
            doc.indentation(at, Default::default(), Default::default()),
            column,
            "indent {at}"
        );
    }
}

fn text(lines: &Value) -> Text {
    Text::from_lines(
        &lines
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap())
            .collect::<Vec<_>>(),
    )
}

#[test]
fn mounts_keep_stored_line_boundaries_across_edits() {
    for row in include_str!("fixtures/yaml_frontmatter_leaf_edits.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let lang = YamlFrontmatterLanguage::new(if row["mode"] == "yaml" {
            NativeLanguage::Yaml
        } else {
            NativeLanguage::Markdown
        });
        let mut doc = lang.parse(text(&row["lines"])).unwrap();
        verify(&doc, &row["initial"]);
        for step in row["steps"].as_array().unwrap() {
            let from: usize = serde_json::from_value(step["from"].clone()).unwrap();
            let to: usize = serde_json::from_value(step["to"].clone()).unwrap();
            doc.apply_changes(
                &ChangeSet::single(Change::from_text(from..to, text(&step["insert"]))).unwrap(),
            )
            .unwrap();
            verify(&doc, &step["expected"]);
            verify(&lang.parse(doc.text().clone()).unwrap(), &step["expected"]);
        }
    }
}
