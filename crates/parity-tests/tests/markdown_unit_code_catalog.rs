use codemirror_rs::{
    language::{
        css::css_language,
        javascript::{JavascriptOptions, javascript_language},
        lezer::NodeProp,
        markdown::{
            MarkdownConfig, MarkdownUnitCodeParser, markdown_code_catalog_utf16,
            markdown_syntax_utf16, markdown_utf16_with_code_language_resolver,
        },
    },
    language_data::{LANGUAGES, LanguageDescription, json_language},
    utf16::{EditorSelection, EditorState, Text, TextInput},
};
use serde_json::{Value, json};

fn descriptions() -> [LanguageDescription; 5] {
    let source = LanguageDescription::match_name(LANGUAGES, "JSON", false)
        .unwrap()
        .source;
    let describe = |name, aliases| LanguageDescription {
        name,
        aliases,
        extensions: &[],
        filename: None,
        source,
    };
    [
        describe("Sheet", &["CSS", "STYLE"][..]),
        describe("Script", &["JS", "Node", "Dupe"]),
        describe("Typed", &["TS", "DuPe"]),
        describe("Greek", &["ΟΣ", "İ", "𐐀x"]),
        describe("Replacement", &["�[js]", "𐐀"]),
    ]
}

#[test]
fn preloaded_catalog_matches_stock_name_order_in_lossless_markdown() {
    use MarkdownUnitCodeParser::{Css, Javascript, Json};

    let catalog = descriptions();
    let reversed: Vec<_> = catalog.iter().rev().collect();
    for line in include_str!("fixtures/markdown_unit_code_catalog.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if let Some(fuzzy) = row["fuzzy"].as_bool() {
            let query: Vec<u16> = serde_json::from_value(row["query"].clone()).unwrap();
            let forward = LanguageDescription::match_name_utf16(&catalog, &query, fuzzy);
            let reverse = LanguageDescription::match_name_refs_utf16(&reversed, &query, fuzzy);
            assert_eq!(
                forward.map(|entry| entry.name),
                row["forward"].as_str(),
                "{row}"
            );
            assert_eq!(
                reverse.map(|entry| entry.name),
                row["reverse"].as_str(),
                "{row}"
            );
            if let Ok(query) = String::from_utf16(&query) {
                let old = LanguageDescription::match_name(&catalog, &query, fuzzy);
                assert_eq!(
                    old.map(std::ptr::from_ref),
                    forward.map(std::ptr::from_ref),
                    "{row}"
                );
            }
            continue;
        }
        let marker = NodeProp::new();
        let prop = |name| marker.add(move |row| row.is_top().then_some(name));
        let parsers = [
            Css(css_language().with_node_props(&[prop("Sheet")])),
            Javascript(
                javascript_language(JavascriptOptions::default())
                    .with_node_props(&[prop("Script")]),
            ),
            Javascript(
                javascript_language(JavascriptOptions {
                    typescript: true,
                    jsx: false,
                })
                .with_node_props(&[prop("Typed")]),
            ),
            Json(json_language().with_node_props(&[prop("Greek")])),
            Css(css_language().with_node_props(&[prop("Replacement")])),
        ];
        let fallback = Json(json_language().with_node_props(&[prop("Default")]));
        let selection = markdown_code_catalog_utf16(catalog.into_iter().zip(parsers));
        let extension = markdown_utf16_with_code_language_resolver(
            MarkdownConfig::default(),
            selection,
            Some(fallback),
        );
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap();
        let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
        let got: Vec<_> = syntax.code_overlays().iter().map(|mount| {
            let host = mount.host_range();
            json!({"host": [host.start, host.end], "name": mount.root_in_source().node_type().unwrap().prop(&marker),
                "ranges": mount.included_ranges().iter().map(|part| [part.start, part.end]).collect::<Vec<_>>()})
        }).collect();
        assert_eq!(json!(got), row["mounts"]);
    }
}
