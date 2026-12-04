use codemirror_languages::language::{
    jinja,
    lezer::{ParseError, SyntaxTree},
    liquid,
};
use serde_json::{Value, json};

fn snapshot(tree: SyntaxTree, len: usize) -> Value {
    assert!(tree.configured_node_types().is_none());
    assert!(!tree.has_incremental_state());
    assert_eq!(tree.root().range(), 0..len);
    let mut nodes = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        assert!(range.start <= range.end && range.end <= len);
        nodes.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!({"nodes": nodes})
}

#[test]
fn direct_template_parses_match_pinned_unit_ranges_and_strict_offsets() {
    let mut differences = Vec::new();
    for line in include_str!("fixtures/template_raw_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let grammar = row["grammar"].as_str().unwrap();
        let parse = match grammar {
            "jinja" => jinja::parse_raw_utf16,
            "liquid" => liquid::parse_raw_utf16,
            other => panic!("unknown template grammar {other}"),
        };
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        for (mode, strict) in [("strict", true), ("recovering", false)] {
            let actual = match parse(&units, strict) {
                Ok(tree) => snapshot(tree, units.len()),
                Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
                Err(error) => panic!("{grammar} {} {mode}: {error}", row["name"]),
            };
            let expected = &row[mode];
            if &actual != expected {
                let first = actual["nodes"]
                    .as_array()
                    .zip(expected["nodes"].as_array())
                    .and_then(|(a, e)| a.iter().zip(e).find(|(a, e)| a != e));
                let detail = first.map_or_else(
                    || format!("{actual} != {expected}"),
                    |(a, e)| format!("{a} != {e}"),
                );
                differences.push(format!("{grammar} {} {mode}: {detail}", row["name"]));
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
