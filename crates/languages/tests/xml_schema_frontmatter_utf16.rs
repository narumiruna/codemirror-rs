use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionSource, PickedCompletion, completion_sources_at,
};
use codemirror_languages::{
    language::{
        html::html_language,
        lezer::{LANGUAGE_DATA, LanguageFacet},
        xml::utf16::{
            XmlAttrSpec, XmlAttribute, XmlElementSpec, XmlSchema, XmlValue, complete_from_schema,
            xml_schema_source,
        },
        yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
    },
    language_data::{xml_language, yaml_language},
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn with_schema<R>(run: impl FnOnce(XmlSchema<'_>) -> R) -> R {
    run(XmlSchema {
        elements: &[
            XmlElementSpec {
                name: &units("root"),
                top: true,
                children: Some(&[&units("leaf")]),
                text_content: &[&units("yes"), &[0xdc00]],
                attributes: &[XmlAttribute::Named(&units("mode"))],
                completion: Some(Completion {
                    detail: Some(&[b'r' as u16, 0xd800]),
                    ..Completion::new(&[])
                }),
            },
            XmlElementSpec {
                name: &units("leaf"),
                ..Default::default()
            },
            XmlElementSpec {
                name: &units("ns:😀"),
                children: Some(&[&units("leaf"), &units("leaf")]),
                ..Default::default()
            },
        ],
        attributes: &[XmlAttrSpec {
            name: &units("mode"),
            values: Some(&[
                XmlValue::Text(&units("one")),
                XmlValue::Completion(Completion {
                    insert: Some(&[b'"' as u16, 0xd800, b'"' as u16]),
                    ..Completion::new(&[0xdc00])
                }),
            ]),
            ..Default::default()
        }],
    })
}

fn support(source: CompletionSource) -> Extension {
    xml_language().utf16_data(LanguageData::default().with("autocomplete", source))
}

fn summarize(item: Completion<'_>) -> Value {
    json!([item.label, item.kind, item.detail, item.insert, item.boost])
}

#[test]
fn registered_schema_matches_pinned_direct_body_queries() {
    let source = with_schema(xml_schema_source);
    let data = support(source.clone());
    let wrapper = YamlUnitFrontmatterLanguage::new(|source| xml_language().parse_utf16(source));
    let mut options: Vec<Arc<PickedCompletion>> = Vec::new();
    let mut ids = |items: &[Arc<PickedCompletion>]| {
        items
            .iter()
            .map(|item| {
                options
                    .iter()
                    .position(|old| Arc::ptr_eq(old, item))
                    .unwrap_or_else(|| {
                        options.push(item.clone());
                        options.len() - 1
                    })
            })
            .collect::<Vec<_>>()
    };
    for line in include_str!("fixtures/xml_schema_frontmatter_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let pos = serde_json::from_value(row["pos"].clone()).unwrap();
        let explicit = row["explicit"].as_bool().unwrap();
        let separator: Option<Vec<u16>> = serde_json::from_value(row["separator"].clone()).unwrap();
        let config = separator.map_or_else(StateConfig::default, |separator| {
            StateConfig::default().with_line_separator(&separator)
        });
        let parser = if row["standalone"] == true {
            xml_language().utf16_extension()
        } else {
            wrapper.extension()
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(pos, pos),
            Extension::group([parser, data.clone(), config.into()]),
        )
        .unwrap();
        let before = completion_sources_at(&state, pos).unwrap();
        let after = state
            .language_data_at::<CompletionSource>("autocomplete", pos, Assoc::After)
            .unwrap();
        assert_eq!(json!(before.len()), row["before"], "{name}: left side");
        assert_eq!(json!(after.len()), row["after"], "{name}: right side");
        assert!(
            before
                .iter()
                .chain(&after)
                .all(|active| Arc::ptr_eq(active, &source))
        );
        let actual = if let [active] = before.as_slice() {
            let result = active(&state, pos, explicit).unwrap();
            let again = active(&state, pos, explicit).unwrap();
            result.map_or(Value::Null, |result| {
                let valid = result.is_valid_for(&state, result.ready(pos).range).unwrap();
                json!({
                    "from": result.from, "to": result.to, "filter": result.filter, "valid": valid,
                    "options": result.options.iter().map(|o| summarize(o.as_completion())).collect::<Vec<_>>(),
                    "first": ids(&result.options), "again": ids(&again.unwrap().options),
                })
            })
        } else {
            // The native source and direct helper only query supported XML sites.
            assert!(source(&state, pos, explicit).unwrap().is_none(), "{name}");
            Value::Null
        };
        assert_eq!(actual, row["result"], "{name}");
        with_schema(|schema| {
            let direct = complete_from_schema(&state, pos, explicit, schema).unwrap();
            if let Some(direct) = direct {
                assert_eq!(json!(direct.from), actual["from"], "{name}: direct from");
                assert_eq!(json!(direct.to), actual["to"], "{name}: direct to");
                assert_eq!(
                    json!(
                        direct
                            .options
                            .iter()
                            .map(|o| summarize(o.as_completion()))
                            .collect::<Vec<_>>()
                    ),
                    actual["options"],
                    "{name}: direct options"
                );
            } else {
                assert!(actual.is_null(), "{name}: direct result missing");
            }
        });
    }
}

#[test]
fn direct_schema_uses_mounted_xml_when_the_top_facet_is_replaced() {
    let alternate = LanguageFacet::new(None);
    let facet = alternate.clone();
    let props = [LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(facet.clone())))];
    let xml = xml_language().with_node_props(&props);
    let yaml = yaml_language().with_node_props(&props);
    let xml_body = YamlUnitFrontmatterLanguage::new(move |input| xml.parse_utf16(input));
    let yaml_body = YamlUnitFrontmatterLanguage::new(move |input| yaml.parse_utf16(input));
    let elements = [XmlElementSpec {
        name: &units("ns:root"),
        top: true,
        ..Default::default()
    }];
    let schema = XmlSchema {
        elements: &elements,
        ..Default::default()
    };
    let source = xml_schema_source(schema);
    for line in include_str!("fixtures/xml_schema_frontmatter_replaced.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let doc = units(row["doc"].as_str().unwrap());
        let pos: usize = serde_json::from_value(row["pos"].clone()).unwrap();
        let explicit = row["explicit"].as_bool().unwrap();
        let parser = match row["parser"].as_str().unwrap() {
            "xml" => xml_body.extension(),
            "yaml" => yaml_body.extension(),
            "bare" => Extension::default(),
            other => panic!("unknown parser: {other}"),
        };
        let state = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(pos, pos),
            Extension::group([
                parser,
                support(source.clone()),
                alternate.of_utf16(LanguageData::default().with("owner", "body")),
            ]),
        )
        .unwrap();
        for (index, side) in [Assoc::Before, Assoc::After].into_iter().enumerate() {
            assert_eq!(
                json!(state.language_data_at::<&str>("owner", pos, side).unwrap()),
                row["owner"][index],
                "{name}: mount on {side:?} side"
            );
            assert!(
                state
                    .language_data_at::<CompletionSource>("autocomplete", pos, side)
                    .unwrap()
                    .is_empty(),
                "{name}: no registration on {side:?} side"
            );
            assert!(
                !xml_language()
                    .is_active_at_utf16(&state, pos, side)
                    .unwrap(),
                "{name}: no stock facet on {side:?} side"
            );
        }
        let label = |option: Completion<'_>| String::from_utf16(option.label).unwrap();
        let direct = complete_from_schema(&state, pos, explicit, schema).unwrap();
        assert_eq!(
            direct.map_or(Value::Null, |r| json!([
                r.from,
                r.to,
                r.options
                    .iter()
                    .map(|o| label(o.as_completion()))
                    .collect::<Vec<_>>()
            ])),
            row["direct"],
            "{name}: borrowed query"
        );
        let owned = source(&state, pos, explicit).unwrap();
        assert_eq!(
            owned.map_or(Value::Null, |r| json!([
                r.from,
                r.to,
                r.options
                    .iter()
                    .map(|o| label(o.as_completion()))
                    .collect::<Vec<_>>()
            ])),
            row["direct"],
            "{name}: owned callback"
        );
        if name == "body start" || name == "empty XML body" {
            // An explicit native query must still stay on the preceding side.
            assert!(
                complete_from_schema(&state, pos, true, schema)
                    .unwrap()
                    .is_none(),
                "{name}"
            );
            assert!(source(&state, pos, true).unwrap().is_none(), "{name}");
        }
    }
}

#[test]
fn an_xml_data_facet_does_not_turn_an_html_body_into_xml() {
    let html = html_language().with_node_props(&[LANGUAGE_DATA.add(|row| {
        row.is_top()
            .then(|| Some(xml_language().data_facet().clone()))
    })]);
    let wrapper = YamlUnitFrontmatterLanguage::new(move |input| html.parse_utf16(input));
    let doc = units("---\nv: x\n---\n<p>x");
    let pos = doc.len();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(pos, pos),
        wrapper.extension(),
    )
    .unwrap();
    assert!(
        xml_language()
            .is_active_at_utf16(&state, pos, Assoc::Before)
            .unwrap()
    );
    with_schema(|schema| {
        assert!(
            complete_from_schema(&state, pos, true, schema)
                .unwrap()
                .is_none()
        );
    });
}

#[test]
fn mounted_schema_follows_parser_and_support_reconfiguration() {
    let source = with_schema(xml_schema_source);
    let parser = Compartment::new();
    let data = Compartment::new();
    let wrapper = YamlUnitFrontmatterLanguage::new(|source| xml_language().parse_utf16(source));
    let doc = Text::from_lines(&[
        &units("---"),
        &units("title: 😀"),
        &units("---"),
        &units("<r"),
    ])
    .unwrap();
    let initial = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(doc.len(), doc.len()),
        Extension::group([
            parser.of(wrapper.extension()),
            data.of(support(source.clone())),
        ]),
    )
    .unwrap();
    let reconfigure = |state: &EditorState, slot: &Compartment, extension| {
        let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
        plan.effects.push(slot.reconfigure(extension));
        plan.apply(state).unwrap().state
    };
    let at_end = |state: &EditorState| completion_sources_at(state, state.text().len()).unwrap();
    let result = |source: &CompletionSource, state: &EditorState| {
        source(state, state.text().len(), false).unwrap().unwrap()
    };
    let original = result(&source, &initial);
    let no_data =
        xml_language().with_node_props(&[LANGUAGE_DATA.add(|row| row.is_top().then_some(None))]);
    for (other, has_xml) in [
        (
            YamlUnitFrontmatterLanguage::new(|units| yaml_language().parse_utf16(units))
                .extension(),
            false,
        ),
        (
            YamlUnitFrontmatterLanguage::new(move |units| no_data.parse_utf16(units)).extension(),
            true,
        ),
        (Extension::default(), false),
    ] {
        let inactive = reconfigure(&initial, &parser, other);
        assert!(at_end(&inactive).is_empty());
        if has_xml {
            assert!(Arc::ptr_eq(
                &result(&source, &inactive).options[0],
                &original.options[0]
            ));
        } else {
            assert!(source(&inactive, doc.len(), true).unwrap().is_none());
        }
        let restored = reconfigure(&inactive, &parser, wrapper.extension());
        assert!(Arc::ptr_eq(&at_end(&restored)[0], &source));
        assert!(Arc::ptr_eq(
            &result(&source, &restored).options[0],
            &original.options[0]
        ));
    }
    let insertion = Text::from_lines(&[&units("😀")]).unwrap();
    let edit = ChangeSet::of(doc.len(), [Change::new(4..4, insertion)]).unwrap();
    let shifted = TransactionPlan::new(edit).apply(&initial).unwrap().state;
    assert!(Arc::ptr_eq(&at_end(&shifted)[0], &source));
    let moved = result(&source, &shifted);
    assert_eq!(moved.from, original.from + 2);
    assert!(Arc::ptr_eq(&moved.options[0], &original.options[0]));

    let detached = reconfigure(&shifted, &data, Extension::default());
    assert!(at_end(&detached).is_empty());
    let restored = reconfigure(&detached, &data, support(source.clone()));
    assert!(Arc::ptr_eq(&at_end(&restored)[0], &source));
    let replacement = reconfigure(&detached, &data, support(with_schema(xml_schema_source)));
    let new_source = at_end(&replacement).pop().unwrap();
    assert!(!Arc::ptr_eq(&new_source, &source));
    assert!(!Arc::ptr_eq(
        &result(&new_source, &replacement).options[0],
        &original.options[0]
    ));
    assert!(Arc::ptr_eq(&at_end(&initial)[0], &source));
    assert_eq!(result(&source, &initial).from, original.from);
}
