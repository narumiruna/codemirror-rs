use std::{ops::Range, sync::Arc};

use codemirror_languages::{
    language::{
        lezer::{LANGUAGE_DATA, LanguageFacet, ParseError, SyntaxNode},
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser::Yaml,
            markdown_syntax_utf16, markdown_utf16_with_code_languages,
        },
        yaml::yaml_syntax_utf16,
    },
    language_data::yaml_language,
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{EditorSelection, EditorState, TextInput},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/markdown_unit_yaml.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn bounds(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn nodes(root: SyntaxNode<'_>) -> Value {
    let mut stack = vec![(0, root)];
    let mut rows = Vec::new();
    while let Some((depth, node)) = stack.pop() {
        let [from, to] = bounds(node.range());
        rows.push(json!([depth, node.term(), node.name(), from, to]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

#[test]
fn yaml_selected_units_match_verified_pins() {
    let mut rows = rows();
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-markdown",
        "@codemirror/lang-yaml",
        "@lezer/lr",
        "@lezer/markdown",
        "@lezer/yaml",
    ] {
        assert!(packages.iter().any(|package| package["name"] == name));
    }
    for package in packages {
        let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|pin| pin["name"] == package["name"])
            .unwrap();
        for key in ["version", "integrity", "commit"] {
            assert_eq!(package[key], pin[key]);
        }
    }
    let stock = yaml_language();
    let strict = stock.configure(Some(true), None);
    for row in rows.filter(|row| row.get("raw").is_some()) {
        let case = &row["raw"];
        let units: Vec<u16> = serde_json::from_value(case["units"].clone()).unwrap();
        let ranges: Vec<[usize; 2]> = serde_json::from_value(case["ranges"].clone()).unwrap();
        let ranges: Vec<_> = ranges.into_iter().map(|[from, to]| from..to).collect();
        for (mode, parser) in [("strict", &strict), ("permissive", stock)] {
            let actual = match parser.parse_utf16_ranges(&units, &ranges) {
                Ok(tree) => nodes(tree.root_at(ranges[0].start).unwrap()),
                Err(ParseError::UnexpectedToken { offset, .. }) => json!({"error": offset}),
                Err(error) => panic!("{} {mode}: {error:?}", row["name"]),
            };
            assert_eq!(actual, case[mode], "{} {mode}", row["name"]);
        }
    }
}

#[test]
fn yaml_range_parsing_keeps_its_strict_limits() {
    let strict = yaml_language().configure(Some(true), None);
    let limit = 1 << 20;
    let mut units = vec![0; limit + 2];
    units[1] = b'a'.into();
    assert!(
        strict
            .parse_utf16_ranges(&units, std::slice::from_ref(&(1..2)))
            .is_ok()
    );
    assert!(matches!(
        strict.parse_utf16_ranges(&units, &[1..2, limit + 1..limit + 2]),
        Err(ParseError::LimitExceeded { offset: 1 }),
    ));
    for ranges in [
        vec![0..2, 1..3],
        vec![0..1, 2..2],
        vec![0..1, limit..2 * limit],
    ] {
        let last = ranges.last().unwrap();
        assert!(matches!(strict.parse_utf16_ranges(&units, &ranges),
            Err(ParseError::InvalidInputRange { offset, end }) if (offset, end) == (last.start, last.end)));
    }
    // The ordinary context depth check still sees the same tokens across a gap.
    let depth = 300;
    let mut units = vec![u16::from(b'['); 1 + depth];
    units.extend([0xd800, 0xdfff, u16::from(b'x')]);
    units.extend(std::iter::repeat_n(u16::from(b']'), depth));
    assert!(matches!(
        strict.parse_utf16_ranges(&units, &[1..depth + 1, depth + 3..units.len()]),
        Err(ParseError::LimitExceeded { offset }) if (1..depth + 1).contains(&offset),
    ));
}

#[test]
fn yaml_code_overlays_use_configured_rows_and_omit_a_strict_failure() {
    let facet = LanguageFacet::new(Some(LanguageData::default().with("probe", "yaml")));
    let source_facet = facet.clone();
    let stock = yaml_language();
    let strict = stock
        .configure(Some(true), None)
        .with_node_props(&[LANGUAGE_DATA
            .add(move |row| (row.name() == "Stream").then(|| Some(source_facet.clone())))]);
    for row in rows().filter(|row| row.get("overlays").is_some()) {
        let source: Vec<u16> = serde_json::from_value(row["source"].clone()).unwrap();
        let extension = markdown_utf16_with_code_languages(
            MarkdownConfig::default(),
            MarkdownUnitCodeConfig {
                code_languages: Arc::new([("yaml".encode_utf16().collect(), Yaml(strict.clone()))]),
                default_code_language: Some(Yaml(stock.clone())),
            },
        );
        let state = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap();
        assert!(yaml_syntax_utf16(&state).unwrap().is_none());
        let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(syntax.root().range(), 0..source.len());
        let overlays: Vec<_> = syntax
            .code_overlays()
            .iter()
            .map(|code| {
                let root = code.root_in_source();
                let root_facet = root.node_type().unwrap().data_facet().unwrap();
                let named = *root_facet == facet;
                assert!(named || root_facet == stock.data_facet());
                let inside = code.included_ranges()[0].start;
                assert_eq!(
                    state
                        .language_data_at::<&str>("probe", inside, Assoc::After)
                        .unwrap(),
                    if named { &["yaml"][..] } else { &[] },
                );
                let ranges: Vec<_> = code.included_ranges().iter().cloned().map(bounds).collect();
                json!({"kind": code.host_kind().name(), "host": bounds(code.host_range()),
                    "ranges": ranges, "nodes": nodes(root), "named": named})
            })
            .collect();
        assert_eq!(json!(overlays), row["overlays"], "{}", row["name"]);
    }
}
