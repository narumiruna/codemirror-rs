use std::sync::{Arc, Mutex};

use codemirror_rs::{
    LanguageData,
    language::{
        wast::{UNIT_SUBLANGUAGES, WastSublanguageMode, WastUnitSublanguage},
        yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
    },
    language_data::{wast_language, yaml_language},
    utf16::{EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

#[test]
fn frontmatter_wast_rules_resolve_rebased_positions_through_the_wrapper() {
    let stock = wast_language();
    let extend = codemirror_rs::language::wast::WastDataFacet::new(Some(
        LanguageData::default().with("probe", "extend"),
    ));
    let replace = codemirror_rs::language::wast::WastDataFacet::new(Some(
        LanguageData::default().with("probe", "replace"),
    ));
    let trace = Arc::new(Mutex::new(Vec::new()));
    let rules = [
        WastUnitSublanguage::new(WastSublanguageMode::Extend, extend, {
            let trace = trace.clone();
            move |node, _| {
                let range = node.range();
                trace
                    .lock()
                    .unwrap()
                    .push(json!(["extend", node.name(), range.start, range.end]));
                matches!(node.name(), "DashLine" | "Keyword")
            }
        }),
        WastUnitSublanguage::new(WastSublanguageMode::Replace, replace, {
            let trace = trace.clone();
            move |node, _| {
                let range = node.range();
                trace
                    .lock()
                    .unwrap()
                    .push(json!(["replace", node.name(), range.start, range.end]));
                matches!(node.name(), "Literal" | "String")
            }
        }),
    ];
    let language = stock
        .configure(Some(true), None)
        .with_node_props(&[UNIT_SUBLANGUAGES.add(move |row| row.is_top().then(|| rules.to_vec()))]);
    let wrapper = YamlUnitFrontmatterLanguage::new(move |units| language.parse_utf16(units));
    for line in include_str!("fixtures/yaml_frontmatter_wast_sublanguage.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                StateConfig::default().with_line_separator(&[58, 58]).into(),
                wrapper.extension(),
                stock.utf16_data(LanguageData::default().with("probe", "body")),
                yaml_language().utf16_data(LanguageData::default().with("probe", "header")),
            ]),
        )
        .unwrap();
        assert!(trace.lock().unwrap().is_empty());
        let expected = row["probes"].as_array().unwrap();
        assert_eq!(expected.len(), doc.len() + 2);
        for (at, expect) in expected.iter().enumerate() {
            for (index, side) in row["sides"].as_array().unwrap().iter().enumerate() {
                let side = side
                    .as_f64()
                    .unwrap_or_else(|| match side.as_str().unwrap() {
                        "Infinity" => f64::INFINITY,
                        "-Infinity" => f64::NEG_INFINITY,
                        text => text.parse().unwrap(),
                    });
                let values = state
                    .language_data_at_with_side::<&str>("probe", at, side)
                    .unwrap();
                let got = json!([values, std::mem::take(&mut *trace.lock().unwrap())]);
                assert_eq!(
                    got, expect[index],
                    "{}: position {at}, side {side}",
                    row["name"]
                );
            }
        }
    }
}
