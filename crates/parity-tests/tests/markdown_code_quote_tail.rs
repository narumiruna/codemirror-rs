use codemirror_rs::{
    language::markdown::{MarkdownSyntaxSource, MarkdownUnitNode, MarkdownUnitSyntax},
    utf16::Text,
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
fn pinned_quote_mark_ownership_at_the_end_of_code() {
    replay(false);
}

#[test]
fn quote_mark_ownership_controls() {
    replay(true);
}

fn replay(control: bool) {
    let mut rows = include_str!("fixtures/markdown_code_quote_tail.jsonl")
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
        let input = if let Some(raw) = row["raw"].as_str() {
            MarkdownSyntaxSource::Raw(raw.encode_utf16().collect())
        } else {
            let lines: Vec<Vec<u16>> = row["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|line| line.as_str().unwrap().encode_utf16().collect())
                .collect();
            let refs: Vec<_> = lines.iter().map(Vec::as_slice).collect();
            MarkdownSyntaxSource::Stored(Text::from_lines(&refs).unwrap())
        };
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
