//! Offline snapshots from SHA-512-verified `@lezer/javascript` 1.5.7.
//! Regenerate with `fixtures/javascript_raw_utf16.mjs` and local archives.

use codemirror_languages::language::{
    javascript::{JavascriptOptions, JavascriptTop, parse_raw_utf16, parse_raw_utf16_ranges},
    lezer::{ParseError, SyntaxTree},
};
use serde_json::{Value, json};

fn snapshot(tree: SyntaxTree, len: usize) -> Value {
    assert!(tree.configured_node_types().is_none());
    assert!(!tree.has_incremental_state());
    assert_eq!(tree.root().range(), 0..len);
    let mut nodes = Vec::new();
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        let range = node.range();
        assert!(range.start <= range.end && range.end <= len);
        nodes.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end,
            node.is_error()
        ]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!({"nodes": nodes})
}

#[test]
fn matches_lossless_oracle_for_both_tops_and_all_dialects() {
    let fixture = include_str!("fixtures/javascript_raw_utf16.jsonl");
    assert!(!fixture.is_empty());
    for line in fixture.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let dialect = row["dialect"].as_str().unwrap();
        let top_name = row["top"].as_str().unwrap();
        let name = row["name"].as_str().unwrap();
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let options = match dialect {
            "js" => JavascriptOptions::default(),
            "ts" => JavascriptOptions {
                typescript: true,
                jsx: false,
            },
            "jsx" => JavascriptOptions {
                typescript: false,
                jsx: true,
            },
            "tsx" => JavascriptOptions {
                typescript: true,
                jsx: true,
            },
            other => panic!("unknown dialect: {other}"),
        };
        let top = match top_name {
            "Script" => JavascriptTop::Script,
            "SingleExpression" => JavascriptTop::SingleExpression,
            other => panic!("unknown top: {other}"),
        };
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let actual = match parse_raw_utf16(top, options, &units, strict) {
                Ok(tree) => snapshot(tree, units.len()),
                Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
                Err(error) => panic!("{dialect} {top_name} {name}, {key}: {error}"),
            };
            assert_eq!(actual, row[key], "{dialect} {top_name} {name}, {key}");
        }
    }
}

#[test]
fn rejects_oversize_input_in_both_modes() {
    let units = vec![0xd800; (1 << 20) + 1];
    for strict in [true, false] {
        assert!(matches!(
            parse_raw_utf16(
                JavascriptTop::Script,
                JavascriptOptions::default(),
                &units,
                strict
            ),
            Err(ParseError::LimitExceeded { offset: 0 })
        ));
    }
}

#[test]
fn ranged_nested_generic_recovery_matches_the_same_complete_tree() {
    let row: Value = include_str!("fixtures/javascript_raw_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|r| r["name"] == "nested generic calls with a missing decorator name")
        .unwrap();
    let mut source = vec![0xd800];
    let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
    source.extend(&units);
    let range = 1..source.len();
    source.push(0xdc00);
    let parse = |strict| {
        parse_raw_utf16_ranges(
            JavascriptTop::SingleExpression,
            JavascriptOptions {
                typescript: true,
                jsx: true,
            },
            &source,
            std::slice::from_ref(&range),
            strict,
        )
    };
    assert!(
        matches!(parse(true), Err(ParseError::UnexpectedToken { offset, .. })
        if json!(offset - range.start) == row["strict"]["offset"])
    );
    assert_eq!(
        snapshot(parse(false).unwrap(), units.len()),
        row["recovering"]
    );
}
