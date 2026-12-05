use codemirror_languages::language::{
    lezer::{ParseError, SyntaxTree},
    php::{PhpTop, parse_raw_utf16},
};
use serde_json::{Value, json};

fn snapshot(tree: SyntaxTree, len: usize) -> Value {
    assert!(tree.configured_node_types().is_none());
    assert!(!tree.has_incremental_state());
    assert_eq!(tree.root().range(), 0..len);
    let mut rows = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        assert!(range.start <= range.end && range.end <= len);
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!({"nodes": rows})
}

#[test]
fn raw_php_matches_the_pin_in_exact_code_unit_coordinates() {
    let mut differences = Vec::new();
    for line in include_str!("fixtures/php_raw_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let top = match row["top"].as_str().unwrap() {
            "Template" => PhpTop::Template,
            "Program" => PhpTop::Program,
            other => panic!("unknown grammar root: {other}"),
        };
        for (mode, strict) in [("strict", true), ("recovering", false)] {
            let actual = match parse_raw_utf16(top, &units, strict) {
                Ok(tree) => snapshot(tree, units.len()),
                Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
                Err(error) => panic!("{top:?} {} {mode}: {error}", row["name"]),
            };
            let expected = &row[mode];
            if &actual != expected {
                let diff = actual["nodes"]
                    .as_array()
                    .zip(expected["nodes"].as_array())
                    .and_then(|(a, b)| a.iter().zip(b).find(|(a, b)| *a != *b));
                let detail = diff.map_or_else(
                    || format!("{actual} != {expected}"),
                    |(a, b)| format!("{a} != {b}"),
                );
                differences.push(format!("{top:?} {} {mode}: {detail}", row["name"]));
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
