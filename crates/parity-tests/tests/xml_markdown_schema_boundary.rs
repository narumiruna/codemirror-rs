//! Pinned XML schema completion at the end of mounted Markdown code.

use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, Transaction,
    language::{
        LanguageData,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_with_parser,
        },
        xml::{XmlElementSpec, XmlSchema},
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{XmlCompletionSource, xml_language, xml_schema_source},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

#[test]
fn xml_schema_completion_stops_at_the_host_side_of_a_closed_fence() {
    let xml = xml_language().configure(None, Some("mounted-xml"));
    let fallback = MarkdownCodeParser::Xml(xml.clone());
    let named = fallback.clone();
    let markdown = markdown_with_parser(
        MarkdownConfig {
            complete_html_tags: false,
            ..Default::default()
        },
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |label| (label == "mx").then(|| named.clone())),
                fallback: Some(fallback),
            }),
            ..Default::default()
        },
    );
    let frontmatter = YamlFrontmatterLanguage::with_xml(xml.clone())
        .state_field(Extension::default())
        .extension();
    let source = xml_schema_source(XmlSchema {
        elements: &[
            XmlElementSpec {
                name: "root",
                top: true,
                children: Some(&["leaf"]),
                ..Default::default()
            },
            XmlElementSpec {
                name: "leaf",
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let data = xml_language().data(LanguageData::default().with("autocomplete", source));
    let mut differences = Vec::new();
    for line in include_str!("fixtures/xml_markdown_schema_boundary.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let parser = match row["host"].as_str().unwrap() {
            "markdown" => markdown.clone(),
            "xml" => xml.extension(),
            "frontmatter" => frontmatter.clone(),
            host => panic!("unexpected host: {host}"),
        };
        let name = row["name"].as_str().unwrap();
        let mut state = EditorState::with_extensions(
            row["before"]["source"].as_str().unwrap(),
            Extension::group([parser, data.clone()]),
        )
        .unwrap();
        let mut inspect = |state: &EditorState, step: &str, expected: &Value| {
            let at = byte(&expected["at"]);
            assert_eq!(state.text().as_str(), expected["source"], "{name}: {step}");
            let sources =
                state.language_data_at::<XmlCompletionSource>("autocomplete", at, Assoc::Before);
            assert_eq!(sources.len(), 1, "{name}: {step}");
            let results = [false, true].map(|explicit| {
                sources[0](state, at, explicit).map(|result| {
                    let options: Vec<_> = result
                        .options
                        .iter()
                        .map(|item| json!([item.label, item.kind, item.boost]))
                        .collect();
                    json!({"from": result.from, "to": result.to, "options": options})
                })
            });
            if json!(results) != expected["results"] {
                differences.push(format!(
                    "{name}: {step}: expected {}, got {}",
                    expected["results"],
                    json!(results)
                ));
            }
        };
        inspect(&state, "before", &row["before"]);
        if let Some(edit) = row["edit"].as_array() {
            let retained = state.clone();
            let at = byte(&edit[0]);
            state
                .update(Transaction::new(
                    ChangeSet::single(Change::new(at..at, edit[1].as_str().unwrap())).unwrap(),
                ))
                .unwrap();
            inspect(&state, "after", &row["after"]);
            inspect(&retained, "retained", &row["before"]);
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
