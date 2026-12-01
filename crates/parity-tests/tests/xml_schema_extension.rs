use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text,
    Transaction,
    autocomplete::{
        Completion,
        session::{CompletionConfig, CompletionSession, SourceId, SourceResult},
    },
    language::xml::{
        NativeXmlSchemaExtension, XmlAttrSpec, XmlAttribute, XmlDocument, XmlElementSpec,
        XmlSchema, XmlValue, xml_completion_source,
    },
    language_data::{
        XmlCompletionSource, xml_auto_close_tags_extension, xml_extension, xml_language_extension,
        xml_schema_source,
    },
    view::EditorView,
};
use serde_json::{Value, json};

fn oracle_schema() -> Extension {
    with_oracle_schema(|schema| NativeXmlSchemaExtension::new(schema).extension())
}

fn with_oracle_schema<T>(build: impl FnOnce(XmlSchema<'_>) -> T) -> T {
    // The extension must outlive the caller's schema, including its strings.
    let root = String::from("root");
    let override_insert = String::from("\"custom\"");
    build(XmlSchema {
        elements: &[
            XmlElementSpec {
                name: &root,
                top: true,
                children: Some(&["zeta", "unknown", "alpha"]),
                text_content: &["yes", "no"],
                completion: Some(Completion {
                    detail: Some("Root"),
                    boost: 1,
                    ..Completion::new("")
                }),
                attributes: &[
                    XmlAttribute::Named("shared"),
                    XmlAttribute::Named("undeclared"),
                    XmlAttribute::Inline(XmlAttrSpec {
                        name: "mode",
                        values: Some(&[
                            XmlValue::Text("one"),
                            XmlValue::Completion(Completion {
                                detail: Some("Override"),
                                insert: Some(&override_insert),
                                ..Completion::new("okay")
                            }),
                            XmlValue::Completion(Completion {
                                kind: Some("enum"),
                                ..Completion::new("\"open\"")
                            }),
                        ]),
                        ..Default::default()
                    }),
                ],
            },
            XmlElementSpec {
                name: "alpha",
                children: Some(&[]),
                ..Default::default()
            },
            XmlElementSpec {
                name: "zeta",
                ..Default::default()
            },
            XmlElementSpec {
                name: "envelope",
                top: true,
                ..Default::default()
            },
        ],
        attributes: &[
            XmlAttrSpec {
                name: "shared",
                values: Some(&[XmlValue::Text("shared value")]),
                completion: Some(Completion {
                    detail: Some("Shared"),
                    ..Completion::new("")
                }),
                ..Default::default()
            },
            XmlAttrSpec {
                name: "z-global",
                global: true,
                ..Default::default()
            },
            XmlAttrSpec {
                name: "a-global",
                global: true,
                ..Default::default()
            },
            XmlAttrSpec {
                name: "mode",
                values: Some(&[XmlValue::Text("fallback")]),
                ..Default::default()
            },
        ],
    })
}

fn summarize(result: Option<SourceResult>) -> Value {
    result.map_or(Value::Null, |result| {
        json!({
            "from": result.from,
            "to": result.to,
            "options": result.options.iter().map(|item| json!({
                "label": item.label, "type": item.kind, "detail": item.detail,
                "boost": item.boost, "apply": item.insert,
            })).collect::<Vec<_>>(),
        })
    })
}

#[test]
fn configured_headless_sources_match_pinned_schema_without_entities() {
    let configured = with_oracle_schema(|schema| xml_extension(schema, true));
    let stock = xml_extension(XmlSchema::default(), true);
    let standalone = with_oracle_schema(xml_schema_source);
    let empty = xml_schema_source(XmlSchema::default());
    let syntax = xml_language_extension();
    assert!(standalone(&EditorState::new("<"), 1, true).is_none());
    for row in include_str!("fixtures/xml_schema_completion.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let marked = row["marked"].as_str().unwrap();
        let at = marked.find('|').unwrap();
        let explicit = row["explicit"].as_bool().unwrap();
        let extension = if row["enabled"] == true {
            &configured
        } else {
            &stock
        };
        let state =
            EditorState::with_extensions(marked.replacen('|', "", 1), extension.clone()).unwrap();
        let sources =
            state.language_data_at::<XmlCompletionSource>("autocomplete", at, Assoc::Before);
        assert_eq!(sources.len(), 1);
        assert_eq!(
            summarize(sources[0](&state, at, explicit)),
            row["result"],
            "{marked}"
        );
        assert!(NativeXmlSchemaExtension::source_for(&state).is_none());
        let syntax_only =
            EditorState::create_from_text(state.text().clone(), None, syntax.clone()).unwrap();
        assert!(
            syntax_only
                .language_data_at::<XmlCompletionSource>("autocomplete", at, Assoc::Before)
                .is_empty()
        );
        let source = if row["enabled"] == true {
            &standalone
        } else {
            &empty
        };
        assert_eq!(
            summarize(source(&syntax_only, at, explicit)),
            row["result"],
            "{marked}"
        );
    }
}

#[test]
fn registered_and_stock_sources_match_pinned_order_ranges_and_metadata() {
    let state = EditorState::create("", None, oracle_schema()).unwrap();
    let configured = NativeXmlSchemaExtension::source_for(&state).unwrap();
    let empty = EditorState::new("");
    assert!(NativeXmlSchemaExtension::source_for(&empty).is_none());
    for row in include_str!("fixtures/xml_schema_completion.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let marked = row["marked"].as_str().unwrap();
        let explicit = row["explicit"].as_bool().unwrap();
        let pos = marked.find('|').unwrap();
        let doc = XmlDocument::parse(Text::new(marked.replacen('|', "", 1)));
        let result = if row["enabled"] == true {
            configured.complete(&doc, pos, explicit)
        } else {
            xml_completion_source(&doc, pos, explicit, XmlSchema::default())
        };
        if marked == "<root>&a|</root>" {
            // The pinned source has no entity completion. Keep the native stock addition.
            assert!(row["result"].is_null());
            assert!(
                result
                    .unwrap()
                    .options
                    .iter()
                    .any(|item| item.label == "&amp;")
            );
            continue;
        }
        assert_eq!(summarize(result), row["result"], "{marked}");
    }
}

#[test]
fn schema_text_content_window_uses_editor_positions_after_edits() {
    let query = |state: &EditorState, head, explicit| {
        let sources =
            state.language_data_at::<XmlCompletionSource>("autocomplete", head, Assoc::Before);
        assert_eq!(sources.len(), 1);
        sources[0](state, head, explicit)
    };
    let mut rows = include_str!("fixtures/xml_schema_text_window.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap());
    let first = rows.next().unwrap();
    let head = first["head"].as_u64().unwrap() as usize;
    let mut state = EditorState::create_from_text(
        Text::new(first["doc"].as_str().unwrap()),
        Some(EditorSelection::single(head, head)),
        with_oracle_schema(|schema| xml_extension(schema, false)),
    )
    .unwrap();
    for row in std::iter::once(first).chain(rows) {
        let step = row["step"].as_str().unwrap();
        if let Some(change) = row["change"].as_array() {
            let from = change[0].as_u64().unwrap() as usize;
            let to = change[1].as_u64().unwrap() as usize;
            let insert = change[2].as_str().unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            state.update(Transaction::new(changes)).unwrap();
        } else if let Some(pick) = row["pick"].as_str() {
            let config = CompletionConfig {
                interaction_delay: Duration::ZERO,
                ..CompletionConfig::default()
            };
            let mut session = CompletionSession::new(&state, config, [SourceId(1)]);
            assert!(session.start_completion(Duration::ZERO));
            let now = session.deadline().unwrap();
            let [request] = session.take_queries(now).try_into().unwrap();
            let result = query(request.state(), request.position, request.explicit);
            assert!(session.finish_query(&request, result, now).unwrap());
            let option = session
                .options()
                .unwrap()
                .into_iter()
                .find(|option| option.item.label == pick)
                .unwrap();
            state
                .update(session.accept(option.id, now).unwrap().unwrap())
                .unwrap();
        }

        let head = state.selection().main().head();
        assert_eq!(state.text().as_str(), row["doc"], "{step}");
        assert_eq!(head, row["head"].as_u64().unwrap() as usize, "{step}");
        let result = query(&state, head, true).unwrap();
        assert_eq!(
            json!({"from": result.from, "to": result.to,
                "labels": result.options.iter().map(|item| &item.label).collect::<Vec<_>>()}),
            row["result"],
            "{step}",
        );
    }
}

#[test]
fn headless_xml_tag_input_handler_is_independent_of_parser_and_schema_sources() {
    let language = xml_language_extension();
    let close = xml_auto_close_tags_extension();
    for (extensions, expected) in [
        (language.clone(), "<a>"),
        (close.clone(), "<a>"),
        (Extension::group([language, close]), "<a></a>"),
    ] {
        let state =
            EditorState::create("<a", Some(EditorSelection::single(2, 2)), extensions).unwrap();
        let mut view = EditorView::new(state);
        view.apply_headless_input(
            2..2,
            ">",
            |state| {
                state
                    .replace_selection(">")
                    .map(|tx| tx.with_user_event("input.type"))
            },
            (),
        )
        .unwrap();
        let state = view.state();
        assert_eq!(state.text().as_str(), expected);
        assert_eq!(state.selection().main().head(), 3);
        assert!(
            state
                .language_data_at::<XmlCompletionSource>("autocomplete", 3, Assoc::Before)
                .is_empty()
        );
    }
}

#[test]
fn winning_registration_retains_identity_until_replaced_or_removed() {
    let compartment = Compartment::new();
    let registration = oracle_schema();
    let fallback = Compartment::new();
    let mut state = EditorState::create(
        "",
        None,
        Extension::group([
            compartment.of(registration.clone()),
            fallback.of(oracle_schema()),
        ]),
    )
    .unwrap();
    let first = NativeXmlSchemaExtension::source_for(&state).unwrap();
    let same = NativeXmlSchemaExtension::source_for(&state.clone()).unwrap();
    assert!(Arc::ptr_eq(&first, &same));

    state
        .update(Transaction::default().with_effects([fallback.reconfigure(oracle_schema())]))
        .unwrap();
    assert!(Arc::ptr_eq(
        &first,
        &NativeXmlSchemaExtension::source_for(&state).unwrap()
    ));

    state
        .update(
            Transaction::default().with_effects([compartment.reconfigure(Extension::default())]),
        )
        .unwrap();
    let second = NativeXmlSchemaExtension::source_for(&state).unwrap();
    assert!(!Arc::ptr_eq(&first, &second));
    state
        .update(Transaction::default().with_effects([compartment.reconfigure(registration)]))
        .unwrap();
    let restored = NativeXmlSchemaExtension::source_for(&state).unwrap();
    assert!(!Arc::ptr_eq(&first, &restored));
    assert!(!Arc::ptr_eq(&second, &restored));

    state
        .update(Transaction::default().with_effects([Extension::default().reconfigure()]))
        .unwrap();
    assert!(NativeXmlSchemaExtension::source_for(&state).is_none());
}
