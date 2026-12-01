use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    autocomplete::session::SourceResult,
    language::{
        LanguageData,
        lezer::LrStateExt,
        markdown::markdown,
        xml::{
            XmlAttrSpec, XmlAttribute, XmlDocument, XmlElementSpec, XmlSchema, XmlValue,
            xml_completion_source,
        },
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{NativeLanguage, XmlCompletionSource, xml_language, xml_schema_source},
    view::{EditorView, LrViewportExt, Viewport},
};
use serde_json::{Value, json};

fn with_schema<T>(use_schema: impl FnOnce(XmlSchema<'_>) -> T) -> T {
    use_schema(XmlSchema {
        elements: &[
            XmlElementSpec {
                name: "root",
                top: true,
                children: Some(&["child"]),
                attributes: &[XmlAttribute::Named("flag")],
                text_content: &["yes"],
                ..Default::default()
            },
            XmlElementSpec {
                name: "child",
                ..Default::default()
            },
        ],
        attributes: &[
            XmlAttrSpec {
                name: "flag",
                values: Some(&[XmlValue::Text("on"), XmlValue::Text("off")]),
                ..Default::default()
            },
            XmlAttrSpec {
                name: "id",
                global: true,
                ..Default::default()
            },
        ],
    })
}

fn source() -> XmlCompletionSource {
    with_schema(xml_schema_source)
}

fn attachment(grammar: Extension, source: XmlCompletionSource) -> Extension {
    Extension::group([
        grammar,
        xml_language().data(LanguageData::default().with("autocomplete", source)),
    ])
}

fn complete(state: &EditorState, at: usize, explicit: bool) -> Option<SourceResult> {
    let sources = state.language_data_at::<XmlCompletionSource>("autocomplete", at, Assoc::Before);
    let [source] = sources.as_slice() else {
        return None;
    };
    source(state, at, explicit)
}

fn capture(result: Option<SourceResult>) -> Value {
    json!(result.map(|result| {
        let options: Vec<_> = result
            .options
            .iter()
            .map(|item| json!([item.label, item.kind, item.boost]))
            .collect();
        json!({"from": result.from, "to": result.to, "options": options})
    }))
}

#[test]
fn published_xml_schema_completion_matches_the_pin() {
    replay(include_str!("fixtures/xml_viewport_schema.jsonl"), false);
}

#[test]
fn frontmatter_xml_schema_uses_only_the_body_and_maps_results_to_the_host() {
    replay(include_str!("fixtures/xml_frontmatter_schema.jsonl"), true);
}

fn replay(rows: &str, frontmatter: bool) {
    for row in rows.lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let text = match row["lines"].as_array() {
            Some(lines) => Text::from_lines(
                &lines
                    .iter()
                    .map(|line| line.as_str().unwrap())
                    .collect::<Vec<_>>(),
            ),
            None => Text::new(row["source"].as_str().unwrap()),
        };
        let at: usize = serde_json::from_value(row["at"].clone()).unwrap();
        let explicit = row["explicit"].as_bool().unwrap();
        if row["lines"].is_array() && row["separator"].is_null() {
            let doc = XmlDocument::parse(text.clone());
            assert_eq!(
                with_schema(|schema| capture(xml_completion_source(&doc, at, explicit, schema))),
                row["result"],
                "direct XML completion: {}",
                row["name"],
            );
        }
        let separator = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |separator| {
                LINE_SEPARATOR.of(separator.into())
            });
        for configured in [false, true] {
            let viewport = !frontmatter && configured;
            let parser = match (frontmatter, configured) {
                (false, false) => xml_language().extension(),
                (false, true) => xml_language().viewport_extension(),
                (true, false) => YamlFrontmatterLanguage::new(NativeLanguage::Xml)
                    .state_field(Extension::default())
                    .extension(),
                (true, true) => YamlFrontmatterLanguage::with_xml(
                    xml_language().configure(None, Some("xml-body")),
                )
                .state_field(Extension::default())
                .extension(),
            };
            let state = EditorState::create_from_text(
                text.clone(),
                None,
                Extension::group([separator.clone(), attachment(parser, source())]),
            )
            .unwrap();
            let mut view = EditorView::<()>::new(state);
            if viewport {
                let len = text.len();
                assert!(
                    view.force_lr_parsing(NativeLanguage::Xml, len, 10_000)
                        .unwrap()
                );
            }
            assert_eq!(
                capture(complete(view.state(), at, explicit)),
                row["result"],
                "{} {} frontmatter={frontmatter} configured={configured}",
                row["name"],
                row["separator"]
            );
        }
    }
}

#[test]
fn published_xml_schema_rejects_carets_inside_raw_crlf() {
    let text = Text::new("<root> \r\n  </root>");
    let seam = text.as_str().find('\n').unwrap();
    let state = EditorState::create_from_text(
        text,
        None,
        Extension::group([
            LINE_SEPARATOR.of("||".into()),
            attachment(xml_language().viewport_extension(), source()),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let eof = view.state().text().len();
    assert!(
        view.force_lr_parsing(NativeLanguage::Xml, eof, 10_000)
            .unwrap()
    );
    assert!(source()(view.state(), seam, true).is_none());
}

#[test]
fn active_xml_viewport_takes_priority_over_a_separate_markdown_snapshot() {
    let state = EditorState::with_extensions(
        "<ro",
        Extension::group([
            markdown(Default::default()),
            attachment(xml_language().viewport_extension(), source()),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    assert!(
        view.force_lr_parsing(NativeLanguage::Xml, 3, 1_000)
            .unwrap()
    );
    let result = complete(view.state(), 3, false).unwrap();
    assert_eq!(result.from, 1);
    assert_eq!(result.options[0].label, "root");
}

#[test]
fn xml_schema_completion_cannot_observe_private_or_stale_parse_work() {
    const XML: NativeLanguage = NativeLanguage::Xml;
    let text = format!(
        "<root id=\"é😀\">\r\n{}<ch\n</root>",
        "  <child/>\r\n".repeat(600)
    );
    let at = text.rfind("<ch").unwrap() + 3;
    let len = text.len();
    let source = source();
    let state = EditorState::with_extensions(
        &text,
        attachment(xml_language().viewport_extension(), source.clone()),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    view.set_viewport_geometry(
        Viewport::around(view.state().text(), std::iter::once(0..24)).unwrap(),
    )
    .unwrap();
    let retained = view.state().clone();
    let initial = retained.xml_syntax_tree(0).unwrap();
    assert!(initial.parsed_to < at);
    assert!(source(&retained, at, false).is_none());
    let stage = view
        .ensure_lr_syntax_tree(XML, len, 32_000)
        .unwrap()
        .unwrap();
    assert!(stage.complete && !initial.complete);
    assert!(source(view.state(), at, false).is_none());
    assert!(view.force_lr_parsing(XML, len, 0).unwrap());
    let result = source(view.state(), at, false).unwrap();
    assert_eq!(result.from, at - 2);
    assert_eq!(result.options[0].label, "child");
    let ready = view.state().clone();
    let change = ChangeSet::single(Change::new(at - 3..at, "text")).unwrap();
    view.update(Transaction::new(change), (), |_| (None, ()))
        .unwrap();
    assert!(source(view.state(), at + 1, false).is_none());
    assert!(view.force_lr_parsing(XML, len + 1, 32_000).unwrap());
    assert!(source(view.state(), at + 1, false).is_none());
    assert!(source(&retained, at, false).is_none());
    assert_eq!(source(&ready, at, false).unwrap().options[0].label, "child");
}
