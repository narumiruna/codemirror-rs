use std::ptr;

use codemirror_language::lezer::select_tags;
use codemirror_languages::{
    language::{
        HighlightContext, TagModifier,
        less::parse_raw_utf16,
        lezer::{
            CLOSED_BY, FOLD, INDENT, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, NodeProp,
            OPENED_BY, ParseError, SyntaxTree, UNIT_FOLD, UNIT_INDENT,
        },
    },
    language_data::{NativeLanguage, less_language},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/less_raw_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn stock_and_overridden_rows_match_the_published_grammar() {
    let expected = fixtures().next().unwrap();
    let rows = expected["types"].as_array().unwrap();
    let stock = less_language();
    assert!(ptr::eq(
        stock.data_facet(),
        NativeLanguage::Less.stylesheet_data_facet().unwrap()
    ));
    assert_eq!(stock.node_types().len(), rows.len());
    for (row, expected) in stock.node_types().zip(rows) {
        let isolate = row.prop(&ISOLATE).copied().flatten().map(|direction| {
            assert_eq!(direction, Isolation::Auto);
            "auto"
        });
        let tags = select_tags(row, std::iter::empty()).map(|rule| {
            rule.tags
                .iter()
                .map(|tag| match tag.modifiers() {
                    [] => tag.name().to_owned(),
                    [TagModifier::Constant] => format!("constant({})", tag.name()),
                    [TagModifier::Special] => format!("special({})", tag.name()),
                    modifiers => panic!("unexpected Less modifiers: {modifiers:?}"),
                })
                .collect::<Vec<_>>()
        });
        let data = row.prop(&LANGUAGE_DATA).and_then(Option::as_ref);
        assert!(data.is_none_or(|facet| facet.id() == stock.data_facet().id()));
        let fold = row.prop(&FOLD).is_some();
        let indent = row.prop(&INDENT).is_some();
        assert_eq!(fold, row.prop(&UNIT_FOLD).is_some());
        assert_eq!(indent, row.prop(&UNIT_INDENT).is_some());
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
                data.is_some(),
                fold,
                indent,
                tags,
            ]),
            *expected,
            "term {}",
            row.term(),
        );
    }

    let marker = NodeProp::new();
    let alternate = LanguageFacet::new(None);
    let marked = stock.with_node_props(&[
        marker.add(|row| match row.name() {
            "StyleSheet" => Some(7),
            "Unit" => Some(8),
            _ => None,
        }),
        LANGUAGE_DATA.add({
            let alternate = alternate.clone();
            move |row| row.is_top().then(|| Some(alternate.clone()))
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
    assert_eq!(json!(changed), expected["props"]);

    let base = stock.parse_utf16(&[]).unwrap();
    let base_root = base.root().node_type().unwrap();
    assert_eq!(
        base_root.data_facet().unwrap().id(),
        stock.data_facet().id()
    );
    let configured = marked.configure(true).parse_utf16(&[]).unwrap();
    let root = configured.root().node_type().unwrap();
    assert_eq!(root.data_facet().unwrap().id(), alternate.id());
    assert_eq!(root.prop(&marker), Some(&7));
    assert_eq!(
        configured.highlight_context(),
        Some(
            HighlightContext::new(NativeLanguage::Less.highlight_id())
                .with_root(root.id(), Some(alternate.id()))
        )
    );
}

#[test]
fn exact_units_match_pinned_trees_and_strict_error_offsets() {
    let stock = less_language();
    let marker = NodeProp::new();
    let marked = stock.with_node_props(&[marker.add(|row| row.is_top().then_some(7))]);
    let seed = marked.parse_utf16(&[]).unwrap();
    assert!(seed.highlight_context().is_some());
    for row in fixtures().skip(1) {
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let name = row["name"].as_str().unwrap();
        assert_eq!(
            snapshot(stock.parse_utf16(&units)),
            row["recovering"],
            "{name}: stock default"
        );
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let bare = parse_raw_utf16(&units, strict);
            if let Ok(tree) = &bare {
                assert!(tree.configured_node_types().is_none());
                assert!(tree.highlight_context().is_none());
            }
            assert_eq!(snapshot(bare), row[key], "{name}: bare {key}");
            let parsed = marked.configure(strict).parse_utf16(&units);
            if let Ok(tree) = &parsed {
                let rows = tree.configured_node_types().unwrap();
                assert!(rows.same_set(seed.configured_node_types().unwrap()));
                assert_eq!(tree.root().prop(&marker), Some(&7));
                assert_eq!(tree.highlight_context(), seed.highlight_context());
            }
            assert_eq!(snapshot(parsed), row[key], "{name}: configured {key}");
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
