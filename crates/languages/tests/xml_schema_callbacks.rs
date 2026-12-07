use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionApply, PickedCompletion, apply_picked_completion, completion_sources_at,
    insert_completion_text,
};
use codemirror_languages::{
    language::{
        markdown::{
            MarkdownUnitCodeConfig, MarkdownUnitCodeParser, markdown_utf16_with_code_languages,
        },
        xml::utf16::{
            XmlAttrSpec, XmlElementSpec, XmlInfoSlot, XmlSchema, XmlValue,
            xml_schema_source_with_info,
        },
        yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
    },
    language_data::xml_language,
};
use codemirror_state::LanguageData;
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, TextInput,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn u(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[test]
fn schema_callbacks_receive_the_generated_pick_and_current_mounted_range() {
    for line in include_str!("fixtures/xml_schema_callbacks.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let applied = log.clone();
        let apply = CompletionApply::new(move |state, item, range| {
            applied.lock().unwrap().push(json!([
                "apply",
                String::from_utf16(&item.label).unwrap(),
                range.start,
                range.end
            ]));
            let plan = insert_completion_text(state, range, &u("\"PICK\""))?;
            state.prepare_transaction(&[plan.as_spec()]).map(Some)
        });
        let option = |label: &str| {
            let mut item = PickedCompletion::from(&Completion::new(&u(label)));
            item.apply = Some(apply.clone());
            Arc::new(item)
        };
        let bare = option("x");
        let quoted = option("\"x\"");
        let values = [
            XmlValue::Shared(&quoted),
            XmlValue::Shared(&quoted),
            XmlValue::Shared(&bare),
            XmlValue::Shared(&bare),
        ];
        let infos = log.clone();
        let name = u("item");
        let mode = u("mode");
        let element = Completion {
            apply: Some(&apply),
            ..Completion::new(&[])
        };
        let source = xml_schema_source_with_info(
            XmlSchema {
                elements: &[XmlElementSpec {
                    name: &name,
                    completion: Some(element),
                    ..Default::default()
                }],
                attributes: &[XmlAttrSpec {
                    name: &mode,
                    global: true,
                    values: Some(&values),
                    ..Default::default()
                }],
            },
            move |slot| {
                let calls = infos.clone();
                matches!(slot, XmlInfoSlot::Element(_) | XmlInfoSlot::Value { .. }).then(|| {
                    Arc::new(move |_s: &EditorState, pick: &PickedCompletion| {
                        let name = String::from_utf16(&pick.label).unwrap();
                        calls.lock().unwrap().push(json!(["info", name]));
                        format!("{name} details")
                    })
                        as codemirror_languages::language::xml::utf16::XmlInfoCallback<String>
                })
            },
        );
        let parser = match row["host"].as_str().unwrap() {
            "direct" => source.extension(true),
            "markdown" => markdown_utf16_with_code_languages(
                Default::default(),
                MarkdownUnitCodeConfig {
                    default_code_language: Some(MarkdownUnitCodeParser::Xml(
                        xml_language().clone(),
                    )),
                    ..Default::default()
                },
            ),
            "frontmatter" => {
                YamlUnitFrontmatterLanguage::with_xml(xml_language().clone()).extension()
            }
            _ => unreachable!(),
        };
        let ext = if row["host"] == "direct" {
            parser
        } else {
            Extension::group([
                parser,
                xml_language().utf16_data(
                    LanguageData::default().with("autocomplete", source.completion_source()),
                ),
            ])
        };
        let state = EditorState::new_with_extensions(
            TextInput::Units(&u(row["doc"].as_str().unwrap())),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap();
        let at = |v: &Value| v.as_u64().unwrap() as usize;
        let c = &row["change"];
        let changes = ChangeSet::of(
            state.text().len(),
            [Change::new(
                at(&c["from"])..at(&c["to"]),
                state.to_text(&u(c["insert"].as_str().unwrap())).unwrap(),
            )],
        )
        .unwrap();
        let state = state.update(&changes, None).unwrap().state;
        let query = |p| {
            let src = completion_sources_at(&state, p).unwrap();
            assert_eq!(src.len(), 1);
            src[0](&state, p, true).unwrap().unwrap()
        };
        let tag = query(at(&row["tag"]));
        let choices = query(at(&row["pos"]));
        assert_eq!(
            json!([choices.from, choices.to]),
            json!([row["from"], row["to"]])
        );
        let opts = &choices.options;
        assert!(Arc::ptr_eq(&opts[0], &quoted) && Arc::ptr_eq(&opts[1], &quoted));
        assert!(!Arc::ptr_eq(&opts[2], &bare) && !Arc::ptr_eq(&opts[2], &opts[3]));
        assert!(source.info(&state, &Arc::new((*quoted).clone())).is_none());
        assert!(log.lock().unwrap().is_empty());
        assert_eq!(
            json!([
                source.info(&state, &tag.options[0]),
                source.info(&state, &opts[2])
            ]),
            row["infos"]
        );
        let accepted = apply_picked_completion(&state, choices.from..choices.to.unwrap(), &opts[0])
            .unwrap()
            .unwrap()
            .apply()
            .unwrap()
            .state;
        assert_eq!(
            accepted.text().to_units(),
            u(row["accepted"].as_str().unwrap())
        );
        assert_eq!(json!(*log.lock().unwrap()), row["log"]);
    }
}
