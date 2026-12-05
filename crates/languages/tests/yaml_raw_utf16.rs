use codemirror_languages::{
    language::lezer::{LANGUAGE_DATA, NodeProp, ParseError, SyntaxTree},
    language_data::yaml_language,
};
use serde_json::{Value, json};

fn snapshot(result: Result<SyntaxTree, ParseError>) -> Value {
    match result {
        Ok(tree) => {
            assert!(!tree.has_incremental_state());
            let mut nodes = Vec::new();
            let mut pending = vec![(0, tree.root())];
            while let Some((depth, node)) = pending.pop() {
                let range = node.range();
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
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected YAML error: {error}"),
    }
}

#[test]
fn raw_yaml_matches_pinned_unit_trees_and_errors() {
    let strict = yaml_language().configure(Some(true), None);
    let relaxed = strict.configure(Some(false), None);
    for line in include_str!("fixtures/yaml_raw_utf16.jsonl").lines() {
        let fixture: Value = serde_json::from_str(line).unwrap();
        let units: Vec<u16> = serde_json::from_value(fixture["units"].clone()).unwrap();
        for (language, policy) in [(&strict, "strict"), (&relaxed, "recovering")] {
            assert_eq!(
                snapshot(language.parse_utf16(&units)),
                fixture[policy],
                "{}: {policy}",
                fixture["name"]
            );
        }
    }
}

#[test]
fn raw_yaml_keeps_configured_rows_and_unit_size_limit() {
    let marker = NodeProp::new();
    let language =
        yaml_language().with_node_props(&[marker.add(|node| node.is_top().then_some(7))]);
    let tree = language.parse_utf16(&[0xD800]).unwrap();
    assert_eq!(tree.root().range(), 0..1);
    assert_eq!(tree.root().prop(&marker), Some(&7));
    assert!(tree.root().prop(&LANGUAGE_DATA).is_some());
    assert_eq!(
        language
            .parse_utf16(&[0xD83D, 0xDE00])
            .unwrap()
            .root()
            .range(),
        0..2
    );
    assert_eq!(language.parse("😀").unwrap().root().range(), 0..4);
    assert_eq!(
        language
            .parse_utf16(&vec![b' ' as u16; (1 << 20) + 1])
            .err(),
        Some(ParseError::LimitExceeded { offset: 0 })
    );
}
