use codemirror_languages::language::{
    angular::{AngularRegionKind, parse_raw_utf16},
    lezer::{ParseError, SyntaxTree},
};
use serde_json::{Value, json};

#[test]
fn raw_angular_trees_and_strict_offsets_match_static_oracle() {
    for line in include_str!("fixtures/angular_raw_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let top = match row["top"].as_str().unwrap() {
            "Content" => AngularRegionKind::Content,
            "Attribute" => AngularRegionKind::Attribute,
            other => panic!("unknown Angular root: {other}"),
        };
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        for (mode, strict) in [("strict", true), ("recovering", false)] {
            let Some(expected) = row.get(mode) else {
                assert!(!strict);
                continue;
            };
            let actual = match parse_raw_utf16(top, &units, strict) {
                Ok(tree) => snapshot(tree, units.len()),
                Err(ParseError::UnexpectedToken { offset, .. }) if strict => {
                    json!({"offset": offset})
                }
                Err(error) => panic!("{top:?} {} {mode}: {error}", row["name"]),
            };
            assert_eq!(&actual, expected, "{top:?} {} {mode}", row["name"]);
        }
    }
}

fn snapshot(tree: SyntaxTree, len: usize) -> Value {
    assert!(tree.configured_node_types().is_none());
    assert!(tree.highlight_context().is_none());
    assert!(!tree.has_incremental_state());
    let root = tree.root();
    assert_eq!(root.range(), 0..len);
    let mut nodes = Vec::new();
    let mut pending = vec![(0, root)];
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
