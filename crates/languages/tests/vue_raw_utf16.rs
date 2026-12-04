use codemirror_languages::language::{
    lezer::{ParseError, SyntaxTree},
    vue::{VueTop, parse_raw_utf16},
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
            range.end,
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!({"nodes": nodes})
}

#[test]
fn raw_vue_replays_pinned_terms_ranges_and_strict_offsets() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/vue_raw_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let top = match row["top"].as_str().unwrap() {
            "Content" => VueTop::Content,
            "Attribute" => VueTop::Attribute,
            other => panic!("unknown Vue top {other}"),
        };
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        for (mode, strict) in [("strict", true), ("recovering", false)] {
            let Some(expected) = row.get(mode) else {
                continue;
            };
            let actual = match parse_raw_utf16(top, &units, strict) {
                Ok(tree) => snapshot(tree, units.len()),
                Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
                Err(error) => panic!("{name}, {mode}: {error}"),
            };
            if &actual != expected {
                mismatches.push(format!("{name}, {mode}:\n{actual}\n!=\n{expected}"));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
