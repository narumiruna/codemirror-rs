use std::{cmp::Ordering, collections::HashMap, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionSection, CompletionSession, CompletionSourceResult, MatchMode,
    PickedCompletion, SectionRank, completion_sources_at,
};
use codemirror_languages::{
    language::xml::utf16::{
        XmlAttrSpec, XmlAttribute, XmlElementSpec, XmlSchema, XmlValue, complete_from_schema,
        xml_extension,
    },
    language_data::{json_language, xml_language},
};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, Precedence, StateConfig, Text,
    TextInput, TransactionPlan,
};
use serde_json::{Value, json};

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[test]
fn schema_source_matches_the_verified_export() {
    let ignored = units("ignored");
    let okay = units("okay");
    let open = units("\"open\"");
    let mut custom = units("\"custom");
    custom.extend([0xd800, u16::from(b'"')]);
    let elements = [
        XmlElementSpec {
            name: &units("root"),
            top: true,
            children: Some(&[
                &units("zeta"),
                &units("missing"),
                &units("alpha"),
                &[0xdc00],
                &units("zeta"),
            ]),
            text_content: &[&units("yes"), &[0xdc00]],
            completion: Some(Completion {
                kind: Some(&units("node")),
                detail: Some(&[b'd' as u16, 0xd800]),
                boost: Some(0),
                insert: Some(&units("<custom>")),
                display_label: Some(&units("R😀")),
                sort_text: Some(&units("a")),
                info: Some(&[b'i' as u16, 0xdc00]),
                section: Some(CompletionSection {
                    name: &units("tags"),
                    rank: SectionRank::Fixed(4),
                }),
                ..Completion::new(&ignored)
            }),
            attributes: &[
                XmlAttribute::Named(&units("shared")),
                XmlAttribute::Named(&units("undeclared")),
                XmlAttribute::Inline(XmlAttrSpec {
                    name: &units("mode"),
                    values: Some(&[
                        XmlValue::Text(&units("one")),
                        XmlValue::Text(&[0xdc00]),
                        XmlValue::Completion(Completion {
                            insert: Some(&custom),
                            detail: Some(&units("override")),
                            ..Completion::new(&okay)
                        }),
                        XmlValue::Completion(Completion {
                            kind: Some(&units("enum")),
                            ..Completion::new(&open)
                        }),
                    ]),
                    ..XmlAttrSpec::default()
                }),
            ],
        },
        XmlElementSpec {
            name: &units("alpha"),
            children: Some(&[]),
            attributes: &[XmlAttribute::Inline(XmlAttrSpec {
                name: &units("mode"),
                values: Some(&[]),
                ..XmlAttrSpec::default()
            })],
            ..XmlElementSpec::default()
        },
        XmlElementSpec {
            name: &units("zeta"),
            completion: Some(Completion {
                detail: Some(&units("first")),
                ..Completion::new(&[])
            }),
            ..XmlElementSpec::default()
        },
        XmlElementSpec {
            name: &units("envelope"),
            top: true,
            ..XmlElementSpec::default()
        },
        XmlElementSpec {
            name: &units("zeta"),
            completion: Some(Completion {
                detail: Some(&units("last")),
                ..Completion::new(&[])
            }),
            ..XmlElementSpec::default()
        },
        XmlElementSpec {
            name: &[0xdc00],
            children: Some(&[&units("alpha")]),
            ..XmlElementSpec::default()
        },
        XmlElementSpec {
            name: &units("�"),
            children: Some(&[&units("envelope")]),
            ..XmlElementSpec::default()
        },
        XmlElementSpec {
            name: &units("ns:😀"),
            children: Some(&[&units("zeta")]),
            ..XmlElementSpec::default()
        },
    ];
    let attributes = [
        XmlAttrSpec {
            name: &units("shared"),
            values: Some(&[XmlValue::Text(&units("first"))]),
            completion: Some(Completion {
                detail: Some(&units("first")),
                ..Completion::new(&[])
            }),
            ..XmlAttrSpec::default()
        },
        XmlAttrSpec {
            name: &units("z-global"),
            global: true,
            ..XmlAttrSpec::default()
        },
        XmlAttrSpec {
            name: &units("a-global"),
            global: true,
            completion: Some(Completion {
                kind: Some(&units("flag")),
                ..Completion::new(&[])
            }),
            ..XmlAttrSpec::default()
        },
        XmlAttrSpec {
            name: &units("shared"),
            values: Some(&[XmlValue::Text(&units("last"))]),
            completion: Some(Completion {
                detail: Some(&units("last")),
                ..Completion::new(&[])
            }),
            ..XmlAttrSpec::default()
        },
        XmlAttrSpec {
            name: &units("mode"),
            values: Some(&[XmlValue::Text(&units("fallback"))]),
            ..XmlAttrSpec::default()
        },
        XmlAttrSpec {
            name: &[0xd800],
            values: Some(&[XmlValue::Text(&units("raw"))]),
            ..XmlAttrSpec::default()
        },
        XmlAttrSpec {
            name: &units("ns:😀"),
            values: Some(&[XmlValue::Text(&units("astral"))]),
            ..XmlAttrSpec::default()
        },
    ];
    let unmarked = elements.map(|elt| XmlElementSpec { top: false, ..elt });
    let same = units("same");
    let flag = units("flag");
    let extra = units("extra");
    let yes = units("yes");
    let on = units("on");
    let quoted_label = units("\"on\"");
    let quoted = Completion::new(&quoted_label);
    let duplicate_elements = [
        XmlElementSpec {
            name: &same,
            ..Default::default()
        },
        XmlElementSpec {
            name: &same,
            text_content: &[&yes, &yes],
            attributes: &[
                XmlAttribute::Named(&flag),
                XmlAttribute::Named(&extra),
                XmlAttribute::Named(&extra),
                XmlAttribute::Inline(XmlAttrSpec {
                    name: &flag,
                    ..Default::default()
                }),
            ],
            ..Default::default()
        },
    ];
    let duplicate_attrs = [
        XmlAttrSpec {
            name: &flag,
            global: true,
            values: Some(&[
                XmlValue::Text(&on),
                XmlValue::Text(&on),
                XmlValue::Completion(quoted),
                XmlValue::Completion(quoted),
            ]),
            ..Default::default()
        },
        XmlAttrSpec {
            name: &flag,
            global: true,
            ..Default::default()
        },
    ];
    let mut schemas = [
        (
            "full",
            XmlSchema {
                elements: &elements,
                attributes: &attributes,
            },
        ),
        (
            "allTop",
            XmlSchema {
                elements: &unmarked,
                attributes: &attributes,
            },
        ),
        ("empty", XmlSchema::default()),
        (
            "duplicates",
            XmlSchema {
                elements: &duplicate_elements,
                attributes: &duplicate_attrs,
            },
        ),
    ]
    .into_iter()
    .map(|(name, schema)| (name, (schema, xml_extension(schema, false), Vec::new())))
    .collect::<HashMap<_, _>>();
    let mut identities = include_str!("fixtures/xml_schema_utf16_identity.jsonl").lines();
    let mut lines = include_str!("fixtures/xml_schema_utf16.jsonl").lines();
    let header: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let probes: Vec<Vec<u16>> = serde_json::from_value(header["probes"].clone()).unwrap();
    let mut differences = Vec::new();
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let pos: usize = serde_json::from_value(row["pos"].clone()).unwrap();
        let separator: Option<Vec<u16>> = serde_json::from_value(row["separator"].clone()).unwrap();
        let config = separator.map_or_else(StateConfig::default, |s| {
            StateConfig::default().with_line_separator(&s)
        });
        let (schema, extension, seen) = schemas.get_mut(row["schema"].as_str().unwrap()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(pos, pos),
            Extension::group([config.into(), extension.clone()]),
        )
        .unwrap();
        let explicit = row["explicit"].as_bool().unwrap();
        let result = complete_from_schema(&state, pos, explicit, *schema).unwrap();
        let actual = result.map_or(Value::Null, |result| {
            let current = state.slice_doc(result.from..result.to.unwrap_or(pos)).unwrap();
            json!({
                "from": result.from,
                "to": result.to,
                "options": result.options.iter().map(|item| summarize(item.as_completion())).collect::<Vec<_>>(),
                "valid": probes.iter().map(|p| {
                    let matches = result.valid_for(p);
                    if let Ok(s) = String::from_utf16(p) {
                        assert_eq!(result.valid_for.matches(&s), matches);
                    }
                    matches
                }).collect::<Vec<_>>(),
                "validCurrent": result.valid_for(&current),
            })
        });
        let sources = completion_sources_at(&state, pos).unwrap();
        let [source] = sources.as_slice() else {
            panic!("{}: expected one registered XML source", row["name"]);
        };
        assert!(Arc::ptr_eq(
            source,
            &completion_sources_at(&state, pos).unwrap()[0]
        ));
        let registered = source(&state, pos, explicit).unwrap();
        let again = source(&state, pos, explicit).unwrap();
        let expected_ids: Value = serde_json::from_str(identities.next().unwrap()).unwrap();
        let actual_ids = json!({
            "name": row["name"],
            "first": option_ids(&registered, seen),
            "again": option_ids(&again, seen),
        });
        if expected_ids != actual_ids {
            differences.push(format!(
                "expected identities: {expected_ids}\nactual identities:   {actual_ids}"
            ));
        }
        let registered = registered.map_or(Value::Null, |result| {
            let range = result.ready(pos).range;
            json!({
                "from": result.from,
                "to": result.to,
                "options": result.options.iter().map(|item| summarize(item.as_completion())).collect::<Vec<_>>(),
                "valid": probes.iter().map(|p| (result.valid_for.as_ref().unwrap())(p, range.clone(), &state)).collect::<Vec<_>>(),
                "validCurrent": result.is_valid_for(&state, range).unwrap(),
            })
        });
        assert_eq!(registered, actual, "{}: registered source", row["name"]);
        if actual != row["result"] {
            differences.push(format!(
                "{}\nexpected: {}\nactual:   {}",
                row["name"], row["result"], actual
            ));
        }
    }
    assert!(identities.next().is_none());
    assert!(
        differences.is_empty(),
        "{} differences:\n{}",
        differences.len(),
        differences.join("\n")
    );
}

fn option_ids(
    result: &Option<CompletionSourceResult>,
    seen: &mut Vec<Arc<PickedCompletion>>,
) -> Option<Vec<usize>> {
    // Keep prior allocations alive, including dynamic choices, to make identity
    // comparisons meaningful across all queries for this source.
    Some(
        result
            .as_ref()?
            .options
            .iter()
            .map(|option| {
                seen.iter()
                    .position(|prior| Arc::ptr_eq(prior, option))
                    .unwrap_or_else(|| {
                        seen.push(option.clone());
                        seen.len() - 1
                    })
            })
            .collect(),
    )
}

#[test]
fn registered_schema_owns_input_and_keeps_a_ready_selection_on_requery() {
    let extension = {
        let name = vec![114, 111, 0xdc00];
        let spec = XmlElementSpec {
            name: &name,
            top: true,
            ..Default::default()
        };
        let first = XmlElementSpec {
            name: &units("root"),
            ..spec
        };
        xml_extension(
            XmlSchema {
                elements: &[first, spec],
                attributes: &[],
            },
            false,
        )
    };
    let state = EditorState::new_with_extensions(
        TextInput::Units(&units("<r")),
        EditorSelection::single(2, 2),
        extension,
    )
    .unwrap();
    let mut session = CompletionSession::new(true);
    let publish = |session: &mut CompletionSession, state: &EditorState| {
        let pos = state.selection().main().head();
        let sources = completion_sources_at(state, pos).unwrap();
        let result = sources[0](state, pos, false).unwrap().unwrap();
        session
            .publish(state, &[result.ready(pos)], MatchMode::Strict, |_, _| {
                Ordering::Equal
            })
            .unwrap();
    };
    publish(&mut session, &state);
    assert_eq!(session.selected_index(), Some(0));
    assert!(session.move_selection(true));
    let previous = session.rows()[1].clone();
    assert_eq!(previous.item.label, [114, 111, 0xdc00]);
    let inserted = Text::from_lines(&[&units("o")]).unwrap();
    let mut edit = TransactionPlan::new(ChangeSet::of(2, [Change::new(2..2, inserted)]).unwrap());
    edit.selection = Some(EditorSelection::single(3, 3));
    let state = edit.apply(&state).unwrap().state;
    publish(&mut session, &state);
    assert_eq!(session.selected_index(), Some(1));
    assert!(Arc::ptr_eq(&previous.item, &session.rows()[1].item));
    assert!(session.accept(&state, &previous).unwrap().is_none());
    let pick = session
        .accept_selected(&state)
        .unwrap()
        .unwrap()
        .apply()
        .unwrap();
    assert_eq!(pick.state.text().to_units(), [60, 114, 111, 0xdc00]);
    assert_eq!(pick.state.selection().main().head(), 4);
    assert!(session.accept_selected(&pick.state).unwrap().is_none());
}

#[test]
fn registered_schema_does_not_hold_unknown_closers() {
    let extension = xml_extension(XmlSchema::default(), false);
    for (doc, pos, explicit) in [("<unknown></u>", 12, false), ("<unknown>", 9, true)] {
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units(doc)),
            EditorSelection::single(pos, pos),
            extension.clone(),
        )
        .unwrap();
        let source = completion_sources_at(&state, pos).unwrap().pop().unwrap();
        let result = source(&state, pos, explicit).unwrap().unwrap();
        assert_eq!(result.options.len(), 1);
        let closer = Arc::downgrade(&result.options[0]);
        drop(result);
        assert!(closer.upgrade().is_none());
    }
}

fn summarize(c: Completion<'_>) -> Value {
    json!([
        c.label,
        c.kind,
        c.detail,
        c.boost,
        c.insert,
        c.display_label,
        c.sort_text,
        c.info,
        c.section.map(|s| json!([
            s.name,
            match s.rank {
                SectionRank::Fixed(n) => json!(n),
                SectionRank::Dynamic => json!("dynamic"),
                SectionRank::ByName => Value::Null,
            }
        ]))
    ])
}

#[test]
fn queries_only_active_xml_and_in_bounds() {
    let strict = xml_language().configure(Some(true), Some("strict XML"));
    for (extension, has_xml) in [
        (Extension::group([]), false),
        (strict.utf16_extension(), true),
        (
            Extension::group([
                strict.utf16_extension(),
                json_language()
                    .utf16_extension()
                    .with_precedence(Precedence::High),
            ]),
            false,
        ),
    ] {
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units("<a/>")),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap();
        assert_eq!(
            complete_from_schema(&state, 0, true, XmlSchema::default())
                .unwrap()
                .is_some(),
            has_xml
        );
        assert!(
            complete_from_schema(&state, usize::MAX, true, XmlSchema::default())
                .unwrap()
                .is_none()
        );
    }
}
