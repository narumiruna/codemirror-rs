use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, LanguageData, Transaction,
    autocomplete::utf16::completion_sources_at,
    language::{
        fold::foldable_in_state,
        get_indentation,
        lezer::{INDENT, LrIndentStrategy, LrUnitIndent, UNIT_INDENT},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            MarkdownUnitCodeConfig, MarkdownUnitCodeParser, MarkdownUnitConfig,
            markdown_utf16_configured, markdown_with_parser,
        },
        utf16::{self as lu, IndentContext},
        xml::{XmlAttrSpec, XmlElementSpec, XmlSchema, XmlValue, utf16 as xu},
        yaml::frontmatter_language::{YamlFrontmatterLanguage, utf16::YamlUnitFrontmatterLanguage},
    },
    language_data::{XmlCompletionSource, xml_language, xml_schema_source},
    utf16 as unit,
};
use serde_json::{Value, json};
use std::{num::NonZeroUsize, sync::Arc};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/xml_mounted_service_sweep.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
}
fn num(v: &Value) -> usize {
    v.as_u64().unwrap() as usize
}
fn inspect(
    row: &Value,
    mode: &str,
    key: &str,
    point: impl Fn(usize) -> Value,
    fold: impl Fn(usize, usize) -> Value,
) {
    let what = (&row["host"], mode, key);
    for (i, expected) in row[key]["positions"].as_array().unwrap().iter().enumerate() {
        assert_eq!(point(i), *expected, "{what:?} at {i}");
    }
    for r in row[key]["folds"].as_array().unwrap() {
        assert_eq!(fold(num(&r[0]), num(&r[1])), r[2], "{what:?} fold {r}");
    }
}

#[test]
fn byte_services_use_the_published_xml_and_outer_markdown_stack_after_edits() {
    let schema = xml_schema_source(XmlSchema {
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
        attributes: &[XmlAttrSpec {
            name: "a",
            global: true,
            values: Some(&[XmlValue::Text("v")]),
            ..Default::default()
        }],
    });
    for row in fixtures() {
        let doc = row["doc"].as_str().unwrap();
        assert!(doc.is_ascii());
        let indent: LrIndentStrategy = Arc::new(|_| Some(17));
        let xml = if row["configured"] == true {
            xml_language().with_node_props(&[
                INDENT.add(move |r| r.is("Attribute").then(|| Some(indent.clone())))
            ])
        } else {
            xml_language().clone()
        };
        let parser = match row["host"].as_str().unwrap() {
            "xml" => xml.extension(),
            "yaml" => YamlFrontmatterLanguage::with_xml(xml)
                .state_field(Extension::default())
                .extension(),
            _ => markdown_with_parser(
                MarkdownConfig {
                    complete_html_tags: false,
                    ..Default::default()
                },
                MarkdownParserConfig {
                    code_languages: Some(MarkdownCodeLanguages::Configured {
                        resolve: Arc::new(|_| None),
                        fallback: Some(MarkdownCodeParser::Xml(xml)),
                    }),
                    ..Default::default()
                },
            ),
        };
        let start = EditorState::with_extensions(
            doc,
            Extension::group([
                parser,
                xml_language().data(LanguageData::default().with("autocomplete", schema.clone())),
            ]),
        )
        .unwrap();
        let edit = &row["edit"];
        let mut edited = start.clone();
        edited
            .update(Transaction::new(
                ChangeSet::single(Change::new(
                    num(&edit[0])..num(&edit[1]),
                    edit[2].as_str().unwrap(),
                ))
                .unwrap(),
            ))
            .unwrap();
        for (key, state) in [("after", &edited), ("before", &start)] {
            inspect(
                &row,
                "bytes",
                key,
                |pos| {
                    let sources = state.language_data_at::<XmlCompletionSource>(
                        "autocomplete",
                        pos,
                        Assoc::Before,
                    );
                    let active = sources.iter().any(|s| Arc::ptr_eq(s, &schema));
                    let r = active.then(|| schema(state, pos, true)).flatten().map(|r| {
                        json!([
                            r.from,
                            r.to,
                            r.options.iter().map(|o| &o.label).collect::<Vec<_>>()
                        ])
                    });
                    json!([
                        get_indentation(state, pos, Default::default(), None).unwrap(),
                        active,
                        r
                    ])
                },
                |a, b| json!(foldable_in_state(state, a, b).map(|r| [r.start, r.end])),
            );
        }
    }
}
fn u(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
#[test]
fn lossless_services_match_in_stock_viewport_and_mounted_states() {
    let schema = xu::xml_schema_source(xu::XmlSchema {
        elements: &[
            xu::XmlElementSpec {
                name: &u("root"),
                top: true,
                children: Some(&[&u("leaf")]),
                ..Default::default()
            },
            xu::XmlElementSpec {
                name: &u("leaf"),
                ..Default::default()
            },
        ],
        attributes: &[xu::XmlAttrSpec {
            name: &u("a"),
            global: true,
            values: Some(&[xu::XmlValue::Text(&u("v"))]),
            ..Default::default()
        }],
    });
    for row in fixtures() {
        let indent: LrUnitIndent = Arc::new(|_| Some(17));
        let xml = if row["configured"] == true {
            xml_language().with_node_props(&[
                UNIT_INDENT.add(move |r| r.is("Attribute").then(|| Some(indent.clone())))
            ])
        } else {
            xml_language().clone()
        };
        let parser = match row["host"].as_str().unwrap() {
            "xml" => xml.stock_viewport_extension_utf16(NonZeroUsize::new(256).unwrap()),
            "yaml" => {
                YamlUnitFrontmatterLanguage::new_ranged(move |s, r| xml.parse_utf16_ranges(s, r))
                    .extension()
            }
            _ => markdown_utf16_configured(
                MarkdownConfig {
                    complete_html_tags: false,
                    ..Default::default()
                },
                MarkdownUnitConfig::default().with_code_languages(MarkdownUnitCodeConfig {
                    default_code_language: Some(MarkdownUnitCodeParser::Xml(xml)),
                    ..Default::default()
                }),
            ),
        };
        let start = unit::EditorState::new_with_extensions(
            unit::TextInput::Units(&u(row["doc"].as_str().unwrap())),
            unit::EditorSelection::single(0, 0),
            unit::Extension::group([
                parser,
                xml_language()
                    .utf16_data(LanguageData::default().with("autocomplete", schema.clone())),
            ]),
        )
        .unwrap();
        let edit = &row["edit"];
        let changes = unit::ChangeSet::of(
            start.text().len(),
            [unit::Change::new(
                num(&edit[0])..num(&edit[1]),
                unit::Text::from_units(&u(edit[2].as_str().unwrap())).unwrap(),
            )],
        )
        .unwrap();
        let edited = start.update(&changes, None).unwrap().state;
        for (key, state) in [("after", &edited), ("before", &start)] {
            let cx = IndentContext::new(state, Default::default()).unwrap();
            inspect(
                &row,
                "units",
                key,
                |pos| {
                    let sources = completion_sources_at(state, pos).unwrap();
                    let active = sources.iter().any(|s| Arc::ptr_eq(s, &schema));
                    let r = active
                        .then(|| schema(state, pos, true).unwrap())
                        .flatten()
                        .map(|r| {
                            json!([
                                r.from,
                                r.to,
                                r.options
                                    .iter()
                                    .map(|o| String::from_utf16(&o.label).unwrap())
                                    .collect::<Vec<_>>()
                            ])
                        });
                    json!([lu::get_indentation(&cx, pos).unwrap(), active, r])
                },
                |a, b| json!(lu::foldable(state, a..b).map(|r| [r.start, r.end])),
            );
        }
    }
}
