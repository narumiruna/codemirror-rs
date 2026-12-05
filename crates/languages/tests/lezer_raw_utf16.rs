use std::ptr;

use codemirror_language::lezer::select_tags;
use codemirror_languages::{
    language::{
        lezer::{
            CLOSED_BY, FOLD, GROUP, INDENT, LANGUAGE_DATA, NodeProp, OPENED_BY, ParseError,
            SyntaxTree,
        },
        lezer_grammar::{parse_raw, parse_raw_utf16},
    },
    language_data::lezer_language,
};
use codemirror_state::utf16::Text;
use serde_json::{Value, json};

#[test]
fn exact_grammar_source_matches_pinned_utf16_and_utf8_oracles() {
    let mut fixtures = include_str!("fixtures/lezer_raw_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let grammar = parse_raw_utf16(&[], true).unwrap();
    let types = grammar.configured_node_types().unwrap();
    let rows: Vec<_> = types
        .iter()
        .map(|row| {
            assert!(row.prop(&FOLD).is_none());
            assert!(row.prop(&INDENT).is_none());
            assert!(row.prop(&LANGUAGE_DATA).is_none());
            let tags = select_tags(row, std::iter::empty())
                .map(|style| style.tags.iter().map(|tag| tag.name()).collect::<Vec<_>>());
            json!([
                row.term(),
                row.name(),
                row.is_top(),
                row.is_error(),
                row.is_skipped(),
                row.is_anonymous(),
                row.prop(&CLOSED_BY),
                row.prop(&OPENED_BY),
                row.prop(&GROUP),
                tags,
            ])
        })
        .collect();
    assert_eq!(json!(rows), fixtures.next().unwrap()["grammarRows"]);
    let bare_bytes = parse_raw("", true).unwrap();
    assert!(bare_bytes.configured_node_types().unwrap().same_set(types));

    let marker = NodeProp::new();
    let handles = [false, true].map(|strict| {
        lezer_language()
            .configure(Some(strict), Some("unit"))
            .with_node_props(&[marker.add(|row| row.is_top().then_some(7))])
    });
    let empty = Text::from_lines(&[&[]]).unwrap();
    let seeds = handles
        .each_ref()
        .map(|handle| handle.parse_utf16(&empty).unwrap());
    for fixture in fixtures {
        let name = fixture["name"].as_str().unwrap();
        let units = if let Some(source) = fixture["source"].as_str() {
            for (strict, key) in [(true, "strict"), (false, "recovering")] {
                let actual = snapshot(parse_raw(source, strict), &grammar, false);
                assert_eq!(actual, fixture["byte"][key], "{name}: byte {key}");
            }
            source.encode_utf16().collect()
        } else {
            serde_json::from_value::<Vec<u16>>(fixture["units"].clone()).unwrap()
        };
        let lines: Vec<_> = units.split(|&unit| unit == 10).collect();
        let text = Text::from_lines(&lines).unwrap();
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let actual = snapshot(parse_raw_utf16(&units, strict), &grammar, false);
            assert_eq!(actual, fixture["unit"][key], "{name}: unit {key}");
            let at = usize::from(strict);
            let configured = handles[at].parse_utf16(&text);
            if let Ok(tree) = &configured {
                let top = tree.root().node_type().unwrap();
                assert_eq!(top.prop(&marker), Some(&7));
                assert!(top.prop(&LANGUAGE_DATA).is_some());
            }
            let actual = snapshot(configured, &seeds[at], true);
            assert_eq!(
                actual, fixture["unit"][key],
                "{name}: configured unit {key}"
            );
        }
    }
}

fn snapshot(parsed: Result<SyntaxTree, ParseError>, grammar: &SyntaxTree, scoped: bool) -> Value {
    match parsed {
        Ok(tree) => {
            assert_eq!(tree.highlight_context().is_some(), scoped);
            let types = tree.configured_node_types().unwrap();
            assert!(types.same_set(grammar.configured_node_types().unwrap()));
            let mut nodes = Vec::new();
            let mut pending = vec![(0, tree.root())];
            while let Some((depth, node)) = pending.pop() {
                assert_eq!(node.language_id().is_some(), scoped);
                assert!(ptr::eq(
                    node.node_type().unwrap(),
                    types.get(node.term()).unwrap()
                ));
                let range = node.range();
                nodes.push(json!([
                    depth,
                    node.term(),
                    node.name(),
                    range.start,
                    range.end,
                    node.is_error(),
                ]));
                pending.extend(node.children().rev().map(|child| (depth + 1, child)));
            }
            json!({"nodes": nodes})
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected native parser error: {error}"),
    }
}
