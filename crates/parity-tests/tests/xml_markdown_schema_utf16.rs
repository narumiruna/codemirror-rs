use std::sync::Arc;

use codemirror_rs::{
    LanguageData,
    autocomplete::utf16::{apply_picked_completion, completion_sources_at},
    language::{
        lezer::{LANGUAGE_DATA, LanguageFacet},
        markdown::{
            MarkdownConfig, MarkdownUnitCodeParser, MarkdownUnitConfig, markdown_utf16_configured,
        },
        xml::utf16::{
            XmlAttrSpec, XmlAttribute, XmlElementSpec, XmlSchema, XmlValue, complete_from_schema,
            xml_schema_source,
        },
    },
    language_data::{json_language, xml_language},
    utf16::{EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn u(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn schema_reads_published_markdown_xml_and_keeps_exact_completion_geometry() {
    let (root, leaf, emoji, mode, global) =
        (u("root"), u("leaf"), u("emoji😀"), u("mode"), u("global"));
    let emoji = [emoji.as_slice(), &[0xdc00]].concat();
    let content = [u("text").as_slice(), &[0xd800]].concat();
    let two = [&[0xd800][..], u("two").as_slice()].concat();
    let schema = XmlSchema {
        elements: &[
            XmlElementSpec {
                name: &root,
                top: true,
                children: Some(&[&leaf]),
                text_content: &[&content],
                attributes: &[XmlAttribute::Named(&mode)],
                ..XmlElementSpec::default()
            },
            XmlElementSpec {
                name: &leaf,
                attributes: &[XmlAttribute::Named(&mode)],
                ..XmlElementSpec::default()
            },
            XmlElementSpec {
                name: &emoji,
                top: true,
                ..XmlElementSpec::default()
            },
        ],
        attributes: &[
            XmlAttrSpec {
                name: &mode,
                values: Some(&[XmlValue::Text(&u("one")), XmlValue::Text(&two)]),
                ..XmlAttrSpec::default()
            },
            XmlAttrSpec {
                name: &global,
                global: true,
                ..XmlAttrSpec::default()
            },
        ],
    };
    let source = xml_schema_source(schema);
    let support =
        xml_language().utf16_data(LanguageData::default().with("autocomplete", source.clone()));
    let facet = LanguageFacet::new(None);
    let alternate = xml_language().with_node_props(&[
        LANGUAGE_DATA.add(move |node| node.is_top().then(|| Some(facet.clone())))
    ]);
    let resolve = Arc::new(move |word: &[u16]| {
        let name = |text: &str| word.iter().copied().eq(text.encode_utf16());
        if name("mx") {
            Some(MarkdownUnitCodeParser::Xml(xml_language().clone()))
        } else if name("facet") {
            Some(MarkdownUnitCodeParser::Xml(alternate.clone()))
        } else if name("json") {
            Some(MarkdownUnitCodeParser::Json(json_language().clone()))
        } else {
            None
        }
    });
    let language = MarkdownUnitConfig::default().with_code_language_resolver(
        resolve,
        Some(MarkdownUnitCodeParser::Xml(xml_language().clone())),
    );
    let validity = [
        u(""),
        u("<root"),
        u("😀"),
        vec![0xdc00],
        u("x y"),
        u("\"one\""),
        u("\"one other\""),
    ];
    for value in include_str!("fixtures/xml_markdown_schema_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(value).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let options = MarkdownConfig {
            complete_html_tags: false,
            ..MarkdownConfig::default()
        };
        let language = if row["withSupport"] == true {
            language.clone().with_default_code_support(support.clone())
        } else {
            language.clone()
        };
        let ext = Extension::group([
            markdown_utf16_configured(options, language),
            StateConfig::default()
                .with_line_separator(&[124, 124])
                .into(),
        ]);
        let at = row["at"].as_u64().unwrap() as usize;
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(at, at),
            ext,
        )
        .unwrap();
        let registered = completion_sources_at(&state, at).unwrap();
        assert_eq!(json!(registered.len()), row["registered"], "{name}");
        assert!(registered.iter().all(|s| Arc::ptr_eq(s, &source)), "{name}");
        for (i, explicit) in [false, true].into_iter().enumerate() {
            let result = source(&state, at, explicit).unwrap().map(|result| json!({
                "from": result.from, "to": result.to,
                "options": result.options.iter().map(|o| json!([
                    o.label, String::from_utf16(o.kind.as_ref().unwrap()).unwrap(), o.boost.unwrap_or(0),
                ])).collect::<Vec<_>>(),
                "validity": validity.iter().map(|v| result.valid_for.as_ref().unwrap()(v, result.from..result.to.unwrap_or(at), &state)).collect::<Vec<_>>(),
            }));
            assert_eq!(
                json!(result),
                row["direct"][i],
                "{name}, explicit={explicit}"
            );
            let borrowed = complete_from_schema(&state, at, explicit, schema)
                .unwrap()
                .map(|result| {
                    json!({
                        "from": result.from, "to": result.to,
                        "options": result.options.iter().map(|option| {
                            let o = option.as_completion();
                            json!([o.label, String::from_utf16(o.kind.unwrap()).unwrap(), o.boost.unwrap_or(0)])
                        }).collect::<Vec<_>>(),
                        "validity": validity.iter().map(|v| result.valid_for(v)).collect::<Vec<_>>(),
                    })
                });
            assert_eq!(
                json!(borrowed),
                row["direct"][i],
                "borrowed: {name}, explicit={explicit}"
            );
        }
        if let Some(pick) = row["pick"].as_object() {
            let reply = source(&state, at, true).unwrap().unwrap();
            let result = apply_picked_completion(
                &state,
                reply.from..reply.to.unwrap_or(at),
                reply.options.last().unwrap(),
            )
            .unwrap()
            .unwrap()
            .apply()
            .unwrap();
            assert_eq!(
                json!(result.state.text().to_lines()),
                pick["lines"],
                "{name}"
            );
            assert_eq!(
                json!(result.state.selection().main().head()),
                pick["caret"],
                "{name}"
            );
            assert_eq!(state.text(), &doc, "{name}");
        }
    }
}
