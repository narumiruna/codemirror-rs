use codemirror_languages::{
    language::{
        lezer::{
            CLOSED_BY, FOLD, GROUP, INDENT, ISOLATE, Isolation, OPENED_BY, ParseError, SyntaxTree,
        },
        rust::parse_raw_utf16,
    },
    language_data::rust_language,
};
use serde_json::{Value, json};

#[test]
fn raw_and_configured_rust_match_exact_pinned_units() {
    let mut failures = Vec::new();
    for line in include_str!("fixtures/rust_raw_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if let Some(properties) = row["properties"].as_array() {
            check_properties(properties);
            continue;
        }
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let bare = parse_raw_utf16(&units, strict);
            let config = rust_language().configure(Some(strict), None);
            let configured = config.parse_utf16(&units);
            if let Ok(tree) = &bare {
                assert!(!tree.has_incremental_state());
                assert!(tree.configured_node_types().is_none());
            }
            if let Ok(tree) = &configured {
                assert!(!tree.has_incremental_state());
                assert!(tree.root().node_type().unwrap().data_facet() == Some(config.data_facet()));
            }
            for (mode, parsed) in [("bare", bare), ("configured", configured)] {
                let actual = snapshot(parsed);
                if actual != row[key] {
                    let label = row["name"].as_str().unwrap();
                    failures.push(format!(
                        "{mode} {label} ({key})\nwant: {}\n got: {actual}",
                        row[key]
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn check_properties(properties: &[Value]) {
    let rust = rust_language();
    let types = rust.node_types();
    assert_eq!(types.len(), properties.len());
    for (row, expected) in types.zip(properties) {
        let isolation = row
            .prop(&ISOLATE)
            .and_then(|value| *value)
            .map(|value| match value {
                Isolation::Auto => "auto",
                Isolation::Ltr => "ltr",
                Isolation::Rtl => "rtl",
            });
        assert_eq!(
            json!([
                row.term(),
                row.name(),
                row.is_top(),
                row.is_error(),
                row.is_skipped(),
                row.is_anonymous(),
                row.prop(&GROUP),
                row.prop(&OPENED_BY),
                row.prop(&CLOSED_BY),
                isolation,
                row.data_facet() == Some(rust.data_facet()),
                row.prop(&FOLD).is_some_and(Option::is_some),
                row.prop(&INDENT).is_some_and(Option::is_some),
            ]),
            *expected,
            "term {} {}",
            row.term(),
            row.name()
        );
    }
}

fn snapshot(parsed: Result<SyntaxTree, ParseError>) -> Value {
    match parsed {
        Ok(tree) => {
            let mut pending = vec![(0, tree.root())];
            let mut nodes = Vec::new();
            while let Some((depth, node)) = pending.pop() {
                let range = node.range();
                nodes.push(json!([
                    depth,
                    node.term(),
                    node.name(),
                    range.start,
                    range.end,
                    node.is_error()
                ]));
                pending.extend(node.children().rev().map(|child| (depth + 1, child)));
            }
            json!({"nodes": nodes})
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => json!({"native error": error.to_string()}),
    }
}
