use std::ptr;

use codemirror_language::lezer::select_tags;
use codemirror_languages::{
    language::{
        json::{JsonDocument, UNIT_FOLD, UNIT_INDENT, parse_raw, parse_raw_utf16},
        lezer::{
            CLOSED_BY, FOLD, INDENT, ISOLATE, Isolation, LANGUAGE_DATA, NodeProp, NodeType,
            OPENED_BY, ParseError, SyntaxTree, UNIT_FOLD as LR_UNIT_FOLD,
            UNIT_INDENT as LR_UNIT_INDENT,
        },
    },
    language_data::{NativeLanguage, json_language},
};
use codemirror_state::{Text, utf16};
use serde_json::{Value, json};

#[test]
fn bare_json_grammar_metadata_matches_pinned_byte_and_unit_parses() {
    let mut fixtures = include_str!("fixtures/json_raw_metadata.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let expected_rows = fixtures.next().unwrap();
    let sample = parse_raw("null", true).unwrap();
    let bare = sample.configured_node_types().unwrap();
    assert_eq!(rows(bare.iter()), expected_rows["raw"]);
    assert!(bare.iter().all(|row| {
        row.prop(&UNIT_FOLD).is_none()
            && row.prop(&UNIT_INDENT).is_none()
            && row.prop(&LR_UNIT_FOLD).is_none()
            && row.prop(&LR_UNIT_INDENT).is_none()
    }));
    assert_eq!(rows(json_language().node_types()), expected_rows["stock"]);

    for fixture in fixtures {
        let name = fixture["name"].as_str().unwrap();
        let units = if let Some(source) = fixture["source"].as_str() {
            for (strict, key) in [(false, "byte"), (true, "strictByte")] {
                let result = snapshot(parse_raw(source, strict), &sample);
                assert_eq!(result, fixture[key], "{name}: {key}");
            }
            source.encode_utf16().collect()
        } else {
            serde_json::from_value::<Vec<u16>>(fixture["units"].clone()).unwrap()
        };
        for (strict, key) in [(false, "unit"), (true, "strictUnit")] {
            let result = snapshot(parse_raw_utf16(&units, strict), &sample);
            assert_eq!(result, fixture[key], "{name}: {key}");
        }
    }
}

#[test]
fn language_handles_keep_their_rows_and_facet() {
    let source = "{\"é😀\": [true]}";
    let units: Vec<_> = source.encode_utf16().collect();
    let text = utf16::Text::from_lines(&[&units]).unwrap();
    let bare = parse_raw(source, true).unwrap();
    let stock = json_language();
    let marker = NodeProp::new();
    let configured = stock.configure(Some(true), Some("custom JSON"));
    let customized = configured.with_node_props(&[marker.add(|row| row.is_top().then_some(7))]);
    assert!(configured != *stock && customized != configured && customized.clone() == customized);
    assert_eq!(customized.name(), "custom JSON");
    assert_ne!(
        stock.node_types().find(|row| row.is_top()).unwrap().id(),
        customized
            .node_types()
            .find(|row| row.is_top())
            .unwrap()
            .id(),
    );

    for (handle, value) in [(stock, None), (&customized, Some(&7))] {
        for tree in [
            handle.parse(source).unwrap(),
            handle.parse_utf16(&text).unwrap(),
        ] {
            let types = tree.configured_node_types().unwrap();
            assert!(!types.same_set(bare.configured_node_types().unwrap()));
            assert!(
                types
                    .iter()
                    .zip(handle.node_types())
                    .all(|(a, b)| ptr::eq(a, b))
            );
            let root = tree.root();
            assert_eq!(
                root.language_id(),
                Some(NativeLanguage::Json.highlight_id())
            );
            assert!(tree.highlight_context().is_some());
            assert!(root.node_type().unwrap().data_facet() == Some(stock.data_facet()));
            assert_eq!(root.prop(&marker), value);
            let object = root.children().next().unwrap();
            assert!(object.prop(&UNIT_FOLD).is_some_and(Option::is_some));
            assert!(object.prop(&UNIT_INDENT).is_some_and(Option::is_some));
            assert!(object.prop(&LR_UNIT_FOLD).is_some_and(Option::is_some));
            assert!(object.prop(&LR_UNIT_INDENT).is_some_and(Option::is_some));
        }
    }
    assert!(bare.root().prop(&marker).is_none());
    let doc = JsonDocument::parse(Text::new(source));
    assert!(ptr::eq(
        doc.root().node_type(),
        stock.node_types().find(|row| row.is_top()).unwrap()
    ));
}

fn rows<'a>(rows: impl Iterator<Item = &'a NodeType>) -> Value {
    Value::Array(
        rows.map(|row| {
            let tags = select_tags(row, std::iter::empty())
                .map(|style| style.tags.iter().map(|tag| tag.name()).collect::<Vec<_>>());
            let isolation = row.prop(&ISOLATE).map(|value| match value {
                Some(Isolation::Auto) => "auto",
                Some(Isolation::Ltr) => "ltr",
                Some(Isolation::Rtl) => "rtl",
                None => "disabled",
            });
            json!([
                row.term(),
                row.name(),
                row.is_top(),
                row.is_error(),
                row.is_skipped(),
                row.is_anonymous(),
                row.prop(&CLOSED_BY),
                row.prop(&OPENED_BY),
                isolation,
                tags,
                row.prop(&FOLD).is_some(),
                row.prop(&INDENT).is_some(),
                row.prop(&LANGUAGE_DATA).is_some(),
            ])
        })
        .collect(),
    )
}

fn snapshot(parsed: Result<SyntaxTree, ParseError>, sample: &SyntaxTree) -> Value {
    match parsed {
        Ok(tree) => {
            let rows = tree.configured_node_types().unwrap();
            assert!(rows.same_set(sample.configured_node_types().unwrap()));
            assert_eq!(tree.highlight_context(), None);
            let mut nodes = Vec::new();
            let mut pending = vec![tree.root()];
            while let Some(node) = pending.pop() {
                assert_eq!(node.language_id(), None);
                let row = node.node_type().unwrap();
                assert!(ptr::eq(row, rows.get(node.term()).unwrap()));
                assert_eq!(node.name(), row.name());
                let range = node.range();
                nodes.push((row.term(), range.start, range.end));
                pending.extend(node.children().rev());
            }
            json!({"nodes": nodes})
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected raw JSON error: {error:?}"),
    }
}
