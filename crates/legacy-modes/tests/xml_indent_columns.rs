use std::num::NonZeroUsize;

use codemirror_language::{StreamDocument, StreamLanguage, StreamSettings};
use codemirror_legacy_modes::{
    LegacyMode,
    legacy_modes::{LegacyXmlConfig, mk_xml},
};
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::StreamParser;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/xml_indent_columns.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn settings(case: &Value) -> StreamSettings {
    StreamSettings {
        tab_size: NonZeroUsize::new(case["tabSize"].as_u64().unwrap() as usize).unwrap(),
        indent_unit: case["unit"].as_u64().unwrap() as usize,
    }
}

fn indentations(doc: &StreamDocument<'_, impl StreamParser>) -> Value {
    let source = doc.text().as_str();
    let indents: Vec<_> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(i, _)| i + 1))
        .map(|pos| json!([pos, doc.indentation(pos, Default::default()).unwrap()]))
        .collect();
    json!(indents)
}

fn parse_case(language: &StreamLanguage<impl StreamParser>, case: &Value) -> Value {
    let doc = language
        .parse(Text::new(case["source"].as_str().unwrap()), settings(case))
        .unwrap();
    indentations(&doc)
}

#[test]
fn matches_pinned_legacy_xml_indentation_columns() {
    let mismatches: Vec<_> = cases()
        .filter_map(|case| {
            let actual = match case["mode"].as_str().unwrap() {
                "xml" => parse_case(LegacyMode::Xml.language(), &case),
                "html" => parse_case(LegacyMode::Html.language(), &case),
                "configured" => {
                    let config = &case["config"];
                    let language = mk_xml(LegacyXmlConfig {
                        multiline_tag_indent_past_tag: config["multilineTagIndentPastTag"]
                            .as_bool()
                            .unwrap(),
                        multiline_tag_indent_factor: config["multilineTagIndentFactor"]
                            .as_u64()
                            .unwrap() as usize,
                        ..LegacyXmlConfig::default()
                    })
                    .language();
                    parse_case(&language, &case)
                }
                name => panic!("unexpected mode: {name}"),
            };
            (actual != case["indents"])
                .then(|| format!("{}: expected {}, got {actual}", case["id"], case["indents"]))
        })
        .collect();
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn replacing_an_attribute_name_scalar_updates_string_indentation() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let supplementary = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let source = bmp["source"].as_str().unwrap();
    let language = LegacyMode::Xml.language();
    let mut doc = language.parse(Text::new(source), settings(&bmp)).unwrap();
    assert_eq!(indentations(&doc), bmp["indents"]);

    let from = source.find('β').unwrap();
    for (old, new, expected) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
        let change = Change::new(from..from + old.len_utf8(), new.to_string());
        doc.apply_changes(&ChangeSet::single(change).unwrap())
            .unwrap();
        assert_eq!(doc.text().as_str(), expected["source"].as_str().unwrap());
        assert_eq!(
            indentations(&doc),
            expected["indents"],
            "{}",
            expected["id"]
        );
    }
}
