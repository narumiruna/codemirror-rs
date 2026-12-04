use codemirror_rs::{
    language::lezer::{NodeProp, ParseError, SyntaxTree},
    language_data::go_language,
};
use serde_json::{Value, json};

fn snapshot(result: Result<SyntaxTree, ParseError>) -> Value {
    match result {
        Ok(tree) => {
            assert!(!tree.has_incremental_state());
            let types = tree.configured_node_types().unwrap();
            let mut pending = vec![(0, tree.root())];
            let mut rows = Vec::new();
            while let Some((depth, node)) = pending.pop() {
                assert!(std::ptr::eq(
                    node.node_type().unwrap(),
                    types.get(node.term()).unwrap(),
                ));
                let range = node.range();
                rows.push(json!([
                    depth,
                    node.term(),
                    node.name(),
                    range.start,
                    range.end
                ]));
                pending.extend(node.children().rev().map(|child| (depth + 1, child)));
            }
            json!({"rows": rows})
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected Go parse error: {error}"),
    }
}

#[test]
fn exact_units_match_pinned_raw_go_parsers() {
    let stock = go_language();
    let strict = stock.configure(Some(true), Some("strict Go"));
    for line in include_str!("fixtures/go_raw_utf16.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let units: Vec<u16> = serde_json::from_value(case["units"].clone()).unwrap();
        for (language, mode) in [(stock, "permissive"), (&strict, "strict")] {
            let result = language.parse_utf16(&units);
            if let Ok(tree) = &result {
                assert_eq!(tree.root().range(), 0..units.len());
            }
            assert_eq!(snapshot(result), case[mode], "{}: {mode}", case["name"]);
        }
    }
}

#[test]
fn raw_go_units_keep_configured_rows_and_do_not_change_byte_ranges() {
    let marker = NodeProp::new();
    let language = go_language()
        .configure(Some(true), None)
        .with_node_props(&[marker.add(|row| (row.name() == "BlockComment").then_some(7))]);
    let source = "/*😀*/\r\npackage 𐐀\r\n";
    let utf16: Vec<_> = source.encode_utf16().collect();
    let (unit_tree, byte_tree) = (
        language.parse_utf16(&utf16).unwrap(),
        language.parse(source).unwrap(),
    );
    for (tree, root_end, comment_end, name_range) in
        [(unit_tree, 20, 6, 16..18), (byte_tree, 24, 8, 18..22)]
    {
        assert_eq!(tree.root().range(), 0..root_end);
        let mut children = tree.root().children();
        let comment = children.next().unwrap();
        assert_eq!(comment.name(), "BlockComment");
        assert_eq!(comment.range(), 0..comment_end);
        assert_eq!(comment.node_type().unwrap().prop(&marker), Some(&7));
        let name = children.next().unwrap().children().last().unwrap();
        assert_eq!(name.name(), "DefName");
        assert_eq!(name.range(), name_range);
    }
}
