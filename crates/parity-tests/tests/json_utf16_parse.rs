use codemirror_rs::{
    language::{json::parse_raw_utf16, lezer::SyntaxTree},
    language_data::json_language,
    utf16::Text,
};
use serde_json::{Value, json};

fn rows(tree: &SyntaxTree) -> Value {
    let mut pending = vec![tree.root()];
    let mut rows = Vec::new();
    while let Some(node) = pending.pop() {
        let range = node.range();
        rows.push(json!([node.name(), range.start, range.end]));
        pending.extend(node.children().rev());
    }
    json!(rows)
}

#[test]
fn json_syntax_preserves_exact_input_units() {
    let language = json_language();
    let strict = language.configure(Some(true), Some("strict JSON"));
    for record in include_str!("fixtures/json_utf16_parse.jsonl").lines() {
        let row: Value = serde_json::from_str(record).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let slices = lines.iter().map(Vec::as_slice).collect::<Vec<_>>();
        let text = Text::from_lines(&slices).unwrap();
        let raw = parse_raw_utf16(&text.to_units(), false).unwrap();
        assert_eq!(rows(&raw), row["tree"], "{}: raw", row["name"]);
        let configured = language.parse_utf16(&text).unwrap();
        assert_eq!(rows(&configured), row["tree"], "{}: handle", row["name"]);
        assert_eq!(
            configured.root().node_type().unwrap().id(),
            language
                .node_types()
                .find(|node| node.is_top())
                .unwrap()
                .id()
        );
        let strict_result = strict.parse_utf16(&text);
        if let Some(expected) = row["errorOffset"].as_u64() {
            let mut offset = None;
            strict_result.unwrap_err().map_offset(|value| {
                offset = Some(value as u64);
                value
            });
            assert_eq!(offset, Some(expected), "{}: strict error", row["name"]);
        } else {
            let tree = strict_result.unwrap();
            assert_eq!(rows(&tree), row["strictTree"], "{}: strict", row["name"]);
        }
    }
}
