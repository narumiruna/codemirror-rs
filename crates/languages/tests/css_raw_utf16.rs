use std::ptr;

use codemirror_languages::{
    language::{
        css::parse_raw_utf16,
        lezer::{
            CLOSED_BY, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, NodeProp, OPENED_BY,
            ParseError, SyntaxTree,
        },
    },
    language_data::{CssTop, css_language},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/css_raw_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn stock_types_match_published_rows() {
    let expected = fixtures().next().unwrap();
    let expected = expected["types"].as_array().unwrap();
    let types = css_language().node_types();
    assert_eq!(types.len(), expected.len());
    for (row, expected) in types.zip(expected) {
        let isolate = row.prop(&ISOLATE).copied().flatten().map(|direction| {
            assert_eq!(direction, Isolation::Auto);
            "auto"
        });
        assert_eq!(
            json!([
                row.term(),
                row.name(),
                row.is_top(),
                row.is_skipped(),
                row.is_error(),
                row.is_anonymous(),
                row.prop(&OPENED_BY),
                row.prop(&CLOSED_BY),
                isolate,
            ]),
            *expected,
            "term {}",
            row.term(),
        );
    }
    assert_eq!(
        css_language().parse_utf16(&[]).unwrap().root().name(),
        "StyleSheet"
    );
}

#[test]
fn bare_and_configured_match_pinned_lezer_rows_and_error_offsets() {
    for props in fixtures().filter(|row| row["props"].is_array()) {
        let top = match props["top"].as_str().unwrap() {
            "StyleSheet" => CssTop::Sheet,
            "Styles" => CssTop::Styles,
            name => panic!("unexpected CSS top: {name}"),
        };
        let stock = css_language().configure(Some(top), None);
        let marker = NodeProp::new();
        let alternate = LanguageFacet::new(None);
        let marked = stock.with_node_props(&[
            marker.add(move |row| match row.name() {
                "ColorLiteral" => Some(8),
                _ if row.term() == top.term() => Some(7),
                _ => None,
            }),
            LANGUAGE_DATA.add({
                let alternate = alternate.clone();
                move |row| (row.term() == top.term()).then(|| Some(alternate.clone()))
            }),
        ]);
        assert!(ptr::eq(stock.data_facet(), marked.data_facet()));
        let changed: Vec<_> = stock
            .node_types()
            .zip(marked.node_types())
            .filter_map(|(old, new)| {
                assert_eq!(old.term(), new.term());
                assert_eq!(old.prop(&marker), None);
                (!ptr::eq(old, new)).then(|| json!([new.term(), new.prop(&marker)]))
            })
            .collect();
        assert_eq!(json!(changed), props["props"]);
        let seed = marked.parse_utf16(&[]).unwrap();
        assert_eq!(
            seed.root().node_type().unwrap().data_facet().unwrap().id(),
            alternate.id()
        );
        let stock_seed = stock.parse_utf16(&[]).unwrap();
        assert_eq!(
            stock_seed
                .root()
                .node_type()
                .unwrap()
                .data_facet()
                .unwrap()
                .id(),
            stock.data_facet().id()
        );
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let marked = marked.configure(None, Some(strict));
            let stock = stock.configure(None, Some(strict));
            for row in
                fixtures().filter(|row| row["top"] == props["top"] && row["name"].is_string())
            {
                let source: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
                let label = format!("{top:?}: {} ({key})", row["name"]);
                let bare = parse_raw_utf16(top, &source, strict);
                if let Ok(tree) = &bare {
                    assert!(tree.configured_node_types().is_none());
                    assert!(tree.highlight_context().is_none());
                }
                assert_eq!(snapshot(bare), row[key], "{label}: bare");
                assert_eq!(
                    snapshot(stock.parse_utf16(&source)),
                    row[key],
                    "{label}: stock"
                );

                let configured = marked.parse_utf16(&source);
                if let Ok(tree) = &configured {
                    let rows = tree.configured_node_types().unwrap();
                    assert!(rows.same_set(seed.configured_node_types().unwrap()));
                    assert_eq!(tree.root().prop(&marker), Some(&7));
                    assert_eq!(tree.highlight_context(), seed.highlight_context());
                }
                assert_eq!(snapshot(configured), row[key], "{label}: configured");
            }
        }
    }
}

fn snapshot(parsed: Result<SyntaxTree, ParseError>) -> Value {
    match parsed {
        Ok(tree) => {
            assert!(!tree.has_incremental_state());
            let mut pending = vec![(0, tree.root())];
            let mut nodes = Vec::new();
            while let Some((depth, node)) = pending.pop() {
                if let Some(rows) = tree.configured_node_types() {
                    assert!(ptr::eq(
                        node.node_type().unwrap(),
                        rows.get(node.term()).unwrap()
                    ));
                }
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
        Err(error) => panic!("unexpected native parse error: {error}"),
    }
}
