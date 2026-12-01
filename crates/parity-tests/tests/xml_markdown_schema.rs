//! Replay schema sources scoped to XML in named and fallback Markdown fences.

use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, Transaction,
    autocomplete::{Completion, session::SourceResult},
    language::{
        LanguageData,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_with_parser,
        },
        xml::{XmlAttrSpec, XmlAttribute, XmlElementSpec, XmlSchema, XmlValue},
    },
    language_data::{XmlCompletionSource, xml_language, xml_schema_source},
};
use serde_json::{Value, json};

fn extension() -> Extension {
    let xml = xml_language();
    let parser = MarkdownCodeParser::Xml(xml.configure(None, Some("xml-mounted")));
    let named = parser.clone();
    let markdown = markdown_with_parser(
        MarkdownConfig {
            complete_html_tags: false,
            ..Default::default()
        },
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |label| (label == "mx").then(|| named.clone())),
                fallback: Some(parser),
            }),
            ..Default::default()
        },
    );
    let source = xml_schema_source(XmlSchema {
        elements: &[
            XmlElementSpec {
                name: "root",
                top: true,
                children: Some(&["leaf"]),
                text_content: &["yes"],
                completion: Some(Completion {
                    detail: Some("Root"),
                    ..Completion::new("")
                }),
                attributes: &[XmlAttribute::Inline(XmlAttrSpec {
                    name: "mode",
                    values: Some(&[
                        XmlValue::Text("one"),
                        XmlValue::Completion(Completion {
                            kind: Some("enum"),
                            insert: Some("\"second\""),
                            ..Completion::new("two")
                        }),
                    ]),
                    ..Default::default()
                })],
            },
            XmlElementSpec {
                name: "leaf",
                children: Some(&[]),
                ..Default::default()
            },
        ],
        attributes: &[XmlAttrSpec {
            name: "id",
            global: true,
            ..Default::default()
        }],
    });
    Extension::group([
        markdown,
        xml.data(LanguageData::default().with("autocomplete", source)),
    ])
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn summarize(result: Option<SourceResult>) -> Value {
    result.map_or(Value::Null, |result| {
        json!({
            "from": result.from, "to": result.to,
            "options": result.options.iter().map(|item| json!({
                "label": item.label, "type": item.kind, "detail": item.detail,
                "boost": item.boost, "apply": item.insert,
            })).collect::<Vec<_>>(),
        })
    })
}

fn inspect(state: &EditorState, row: &Value, step: &str) {
    let probe = &row[step];
    let name = row["name"].as_str().unwrap();
    assert_eq!(state.text().as_str(), probe["source"], "{name} {step}");
    let at = byte(&probe["at"]);
    let sources = state.language_data_at::<XmlCompletionSource>("autocomplete", at, Assoc::Before);
    assert_eq!(
        sources.len(),
        usize::from(row["active"].as_bool().unwrap()),
        "{name} {step}"
    );
    let result = sources
        .first()
        .and_then(|source| source(state, at, row["explicit"].as_bool().unwrap()));
    let expected = &probe["result"];
    if row["crossesGap"] == true {
        // A native completion cannot replace the Markdown quote prefix.
        let range = byte(&expected["from"])..byte(&expected["to"]);
        assert!(state.text().slice(range).unwrap().contains("\r\n>"));
        assert!(result.is_none(), "{name} {step}");
    } else {
        assert_eq!(&summarize(result), expected, "{name} {step}");
    }
}

#[test]
fn xml_schema_queries_keep_markdown_host_ranges_and_context() {
    let extension = extension();
    for line in include_str!("fixtures/xml_markdown_schema.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["before"]["source"].as_str().unwrap();
        let mut state = EditorState::with_extensions(source, extension.clone()).unwrap();
        inspect(&state, &row, "before");
        if let Some(change) = row["after"]["change"].as_array() {
            let retained = state.clone();
            let range = byte(&change[0])..byte(&change[1]);
            let changes =
                ChangeSet::single(Change::new(range, change[2].as_str().unwrap())).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            inspect(&state, &row, "after");
            inspect(&retained, &row, "before");
        }
    }
}
