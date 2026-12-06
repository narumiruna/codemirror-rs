use codemirror_rs::language::markdown::{
    MarkdownSyntaxSource, MarkdownUnitNode, MarkdownUnitSyntax,
};
use serde_json::{Value, json};

fn nodes(node: MarkdownUnitNode<'_>, depth: usize, rows: &mut Vec<Value>) {
    let range = node.range();
    rows.push(json!([depth, node.kind().name(), range.start, range.end]));
    for child in node.children() {
        nodes(child, depth + 1, rows);
    }
}

#[test]
fn pinned_block_ownership_after_a_blank_list_opener() {
    replay(false);
}

#[test]
fn blank_list_opener_controls() {
    replay(true);
}

fn replay(control: bool) {
    let mut rows = include_str!("fixtures/markdown_blank_item_gap.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    for (group, name) in [
        ("packages", "@codemirror/lang-markdown"),
        ("referenceDependencies", "@lezer/markdown"),
    ] {
        let expected = manifest[group]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap();
        let captured = header["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap();
        for key in ["version", "commit", "integrity"] {
            assert_eq!(captured[key], expected[key], "{name}: {key}");
        }
    }

    let mut mismatches = Vec::new();
    for row in rows.filter(|row| row["control"] == control) {
        let input =
            MarkdownSyntaxSource::Raw(row["raw"].as_str().unwrap().encode_utf16().collect());
        let mut actual = Vec::new();
        if let Some(syntax) = MarkdownUnitSyntax::parse(input) {
            nodes(syntax.root(), 0, &mut actual);
        }
        let actual = json!(actual);
        let expected = &row["nodes"];
        if &actual != expected {
            mismatches.push(format!(
                "{}:\n  native {actual}\n  pinned {expected}",
                row["name"]
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}
