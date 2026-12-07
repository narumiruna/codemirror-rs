use std::{cmp::Ordering, time::Duration};

use codemirror_rs::{
    Transaction,
    autocomplete::utf16::{
        Completion, CompletionSourceConfig, CompletionSourceSession, completion_sources_at,
        picked_completion,
    },
    language::xml::{
        XmlUnitViewport,
        utf16::{
            XmlAttrSpec, XmlAttribute, XmlElementSpec, XmlSchema, XmlValue, complete_from_schema,
            xml_extension,
        },
        xml_syntax_utf16,
    },
    utf16::{
        EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        command_keys::{CompletionCommitSession, commit_completion_character},
        setup::basic_setup,
        view::{EditorView, keymap::KeyPlatform},
    },
};
use serde_json::{Value, json};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn namespaced_schema_keys_reach_the_lossless_completion_input_route() {
    let tag_keys = [units(">"), units("😀"), vec![0xd800]];
    let attr_keys = [units("=")];
    let val_keys = [units(" ")];
    let name = units("ns:root");
    let attr = units("xmlns:ns");
    let ignored = units("ignored");
    let uri = units("urn:example");
    let quoted_uri = units("\"urn:example:😀\"");
    let other_uri = units("\"other\"");
    let schema = XmlSchema {
        elements: &[XmlElementSpec {
            name: &name,
            attributes: &[XmlAttribute::Named(&attr)],
            completion: Some(Completion {
                insert: Some(&name),
                commit_characters: Some(&tag_keys),
                ..Completion::new(&ignored)
            }),
            ..Default::default()
        }],
        attributes: &[XmlAttrSpec {
            name: &attr,
            global: true,
            values: Some(&[
                XmlValue::Completion(Completion {
                    insert: Some(&quoted_uri),
                    commit_characters: Some(&val_keys),
                    ..Completion::new(&uri)
                }),
                XmlValue::Completion(Completion {
                    commit_characters: Some(&[]),
                    ..Completion::new(&other_uri)
                }),
            ]),
            completion: Some(Completion {
                commit_characters: Some(&attr_keys),
                ..Completion::new(&[])
            }),
        }],
    };
    let extension = Extension::group([
        basic_setup(),
        xml_extension(schema, false),
        StateConfig::default()
            .with_line_separator(&units("||"))
            .into(),
    ]);
    for line in include_str!("fixtures/xml_schema_commit_keys.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let case = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let pos = serde_json::from_value(row["pos"].clone()).unwrap();
        let explicit = row["explicit"].as_bool().unwrap();
        let key: Vec<u16> = serde_json::from_value(row["key"].clone()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(pos, pos),
            extension.clone(),
        )
        .unwrap();
        // The pinned sources read a tree published through the end of the document.
        let state = XmlUnitViewport::default()
            .force(&state, text.len(), usize::MAX)
            .unwrap()
            .map_or(state, |tr| tr.state);
        assert!(
            xml_syntax_utf16(&state).unwrap().unwrap().complete(),
            "{case}: incomplete published XML tree"
        );
        let mut view = EditorView::new(state.clone());
        let direct = complete_from_schema(&state, pos, explicit, schema)
            .unwrap()
            .unwrap_or_else(|| panic!("{case}: no direct completion at {pos}"));
        let sources = completion_sources_at(&state, pos).unwrap();
        let [source] = sources.as_slice() else {
            panic!("{case}: expected one registered source");
        };
        let result = source(&state, pos, explicit).unwrap().unwrap();
        assert_eq!(
            json!([direct.from, direct.to]),
            json!([row["from"], row["to"]]),
            "{case}"
        );
        assert_eq!((result.from, result.to), (direct.from, direct.to), "{case}");

        // Open the actual registered source, then route the key before ordinary input.
        let mut session =
            CompletionSourceSession::new(&state, CompletionSourceConfig::default(), |_, _| {
                Ordering::Equal
            })
            .unwrap();
        assert!(session.start_completion(Duration::ZERO));
        let now = Duration::from_millis(50);
        assert!(session.poll(now).unwrap());
        let ready = session.ready().unwrap();
        let selected = &ready.rows()[ready.selected_index().unwrap()].item;
        assert_eq!(json!(selected.label), row["selected"], "{case}");
        let update = commit_completion_character(
            &mut view,
            CompletionCommitSession::Sources(&mut session),
            &key,
            Default::default(),
            KeyPlatform::Linux,
            now,
        )
        .unwrap();
        let trace = update.map_or_else(Vec::new, |update| {
            let [step] = update.transactions() else {
                panic!("{case}: expected one pick transaction");
            };
            let tr = step.transaction();
            let item = tr.annotation(picked_completion()).unwrap();
            vec![json!({
                "label": item.label, "keys": item.commit_characters,
                "event": tr.annotation(Transaction::user_event_annotation()),
                "scroll": tr.scroll_into_view,
                "lines": tr.state.text().to_lines(), "caret": tr.state.selection().main().head(),
            })]
        });
        assert_eq!(json!(trace), row["trace"], "{case}");
        let summarize = |c: Completion<'_>| json!([c.label, c.insert, c.commit_characters]);
        assert_eq!(
            json!(
                direct
                    .options
                    .iter()
                    .map(|o| summarize(o.as_completion()))
                    .collect::<Vec<_>>()
            ),
            row["options"],
            "{case}: borrowed options"
        );
        assert_eq!(
            json!(
                result
                    .options
                    .iter()
                    .map(|o| summarize(o.as_completion()))
                    .collect::<Vec<_>>()
            ),
            row["options"],
            "{case}: registered options"
        );
        assert_eq!(state.text(), &text, "{case}: retained input snapshot");
    }
}
