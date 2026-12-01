use codemirror_languages::language::{
    brackets::{BracketConfig, BracketDirection},
    rust::RustDocument,
};
use codemirror_state::Text;
use serde_json::{Value, json};

#[test]
fn configured_plain_brackets_use_exact_rust_terms() {
    for line in include_str!("fixtures/rust_plain_bracket_terms.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let doc = RustDocument::parse(Text::new(row["source"].as_str().unwrap()));
        assert!(!doc.is_recovered(), "{name}");
        let config = BracketConfig {
            brackets: row["brackets"].as_str().unwrap(),
            max_scan_distance: unsigned(&row["maxScanDistance"]),
            ..BracketConfig::default()
        };
        for check in row["checks"].as_array().unwrap() {
            let at = unsigned(&check[0]);
            let (dir, op) = match check[1].as_i64().unwrap() {
                1 => (BracketDirection::Forward, at),
                -1 => (BracketDirection::Backward, at - 1),
                dir => panic!("invalid direction {dir}"),
            };
            let node = doc
                .nodes()
                .filter(|node| node.range().contains(&op))
                .last()
                .unwrap();
            assert_eq!(node.kind().name(), "ArithOp", "{name} at {at}");
            assert_eq!(
                json!(node.node_type().unwrap().term()),
                check[2],
                "{name} at {at}"
            );
            let range = |r: std::ops::Range<usize>| [r.start, r.end];
            let hit = doc.match_bracket_at(at, dir, config);
            let encoded = hit.map(|hit| (range(hit.start), hit.end.map(range), hit.matched));
            assert_eq!(json!(encoded), check[3], "{name} at {at}");
        }
    }
}

fn unsigned(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
