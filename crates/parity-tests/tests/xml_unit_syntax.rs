use std::{collections::HashMap, ops::Range, sync::Arc};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, LanguageData, Transaction,
    language::{
        HighlightTag,
        lezer::{
            LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxTree,
            UNIT_BRACKET_MATCHING_HANDLE, select_lr_parent_syntax_utf16, style_tags,
            unit_highlight_snapshot,
        },
        utf16::{BracketConfig, match_brackets},
        xml::xml_syntax_utf16,
    },
    language_data::{NativeLanguage, json_language, xml_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence,
        StateConfig, Text, TextInput, TransactionPlan, commands::CommentTokens,
    },
};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/xml_unit_syntax.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn rows(tree: &SyntaxTree) -> Value {
    let types = tree.configured_node_types().unwrap();
    let mut rows = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        assert!(std::ptr::eq(
            node.node_type().unwrap(),
            types.get(node.term()).unwrap()
        ));
        let range = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

#[test]
fn raw_xml_units_match_pinned_parsers() {
    let stock = xml_language();
    let strict = stock.configure(Some(true), Some("strict XML"));
    for row in fixture().filter(|row| row["kind"] == "raw") {
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        for (language, mode) in [(stock, "permissive"), (&strict, "strict")] {
            let result = match language.parse_utf16(&units) {
                Ok(tree) => {
                    assert_eq!(tree.root().range(), 0..units.len());
                    assert!(!tree.has_incremental_state());
                    json!({"rows": rows(&tree)})
                }
                Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
                Err(error) => panic!("{} {mode}: {error}", row["name"]),
            };
            assert_eq!(result, row[mode], "{}: {mode}", row["name"]);
        }
    }
}

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn root_prop(facet: Option<LanguageFacet>) -> codemirror_rs::language::lezer::NodePropSource {
    LANGUAGE_DATA.add(move |row| row.is_top().then(|| facet.clone()))
}

fn probe(value: &'static str) -> LanguageData {
    LanguageData::default().with("probe", value)
}

fn range(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn assert_syntax_services(state: &EditorState, row: &Value) {
    let name = &row["name"];
    let snapshot = unit_highlight_snapshot(state).unwrap().unwrap();
    let len = state.text().len();
    assert_eq!(
        snapshot.highlight_context(0..len).unwrap().language(),
        NativeLanguage::Xml.highlight_id()
    );
    let clips: Vec<[usize; 2]> = serde_json::from_value(row["clips"].clone()).unwrap();
    for (i, [from, to]) in clips.into_iter().enumerate() {
        let mut spans: Vec<(usize, usize, String)> = Vec::new();
        for span in snapshot.highlights(from..to).unwrap() {
            assert!(from <= span.range.start && span.range.end <= to);
            let tags = span
                .tags
                .iter()
                .map(HighlightTag::name)
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(last) = spans.last_mut()
                && last.1 == span.range.start
                && last.2 == tags
            {
                last.1 = span.range.end;
            } else {
                spans.push((span.range.start, span.range.end, tags));
            }
        }
        assert_eq!(json!(spans), row["paint"][i], "{name}: clip {i}");
    }
    let mut matches = Vec::new();
    for at in 0..=len {
        for (dir, side) in [(-1, Assoc::Before), (1, Assoc::After)] {
            if let Some(hit) = match_brackets(state, at, side, BracketConfig::default()).unwrap() {
                matches.push(json!([
                    at,
                    dir,
                    range(hit.start),
                    hit.end.map(range),
                    hit.matched
                ]));
            }
        }
    }
    assert_eq!(json!(matches), row["brackets"], "{name}: brackets");

    for probe in row["parent"].as_array().unwrap() {
        let at = probe[0].as_u64().unwrap() as usize;
        let mut plan = TransactionPlan::new(ChangeSet::of(len, []).unwrap());
        plan.selection = Some(EditorSelection::single(at, at));
        let mut selected = plan.apply(state).unwrap().state;
        for step in probe[1].as_array().unwrap() {
            let plan = select_lr_parent_syntax_utf16(&selected).unwrap().unwrap();
            assert!(plan.changes.is_empty());
            let main = plan.selection.as_ref().unwrap().main();
            assert_eq!(
                json!([
                    main.from(),
                    main.to(),
                    main.undirectional(),
                    plan.annotation(Transaction::user_event_annotation()),
                    plan.scroll_into_view
                ]),
                *step,
                "{name}: parent at {at}"
            );
            selected = plan.apply(&selected).unwrap().state;
        }
        assert!(
            select_lr_parent_syntax_utf16(&selected).unwrap().is_none(),
            "{name}: parent at {at}"
        );
    }
}

fn assert_data(state: &EditorState, row: &Value, prefixes: &[Vec<u16>]) {
    let xml = xml_language();
    let units = state.text().to_units();
    let pair = units.windows(2).position(|pair| pair == [0xd83d, 0xde00]);
    let queries = [0, pair.map_or(0, |at| at + 1), units.len()].map(|at| {
        [Assoc::Before, Assoc::After].map(|side| {
            let data = state.language_data_at::<&str>("probe", at, side).unwrap();
            let comments: Vec<_> = state
                .language_data_at::<CommentTokens>("commentTokens", at, side)
                .unwrap()
                .into_iter()
                .map(|tokens| (tokens.block.unwrap(), tokens.line))
                .collect();
            let indent: Vec<_> = state
                .language_data_at::<fn(&[u16]) -> bool>("indentOnInput", at, side)
                .unwrap()
                .into_iter()
                .map(|test| {
                    prefixes
                        .iter()
                        .map(|prefix| test(prefix))
                        .collect::<Vec<_>>()
                })
                .collect();
            json!({"presence": xml.is_active_at_utf16(state, at, side).unwrap(), "probe": data,
                "comments": comments, "indent": indent})
        })
    });
    assert_eq!(json!(queries), row["data"], "{}: data", row["name"]);
    assert!(
        !xml.is_active_at_utf16(state, units.len() + 1, Assoc::After)
            .unwrap()
    );
    assert_eq!(
        json!(
            xml.find_regions_utf16(state)
                .unwrap()
                .into_iter()
                .map(range)
                .collect::<Vec<_>>()
        ),
        row["regions"],
        "{}: regions",
        row["name"]
    );
}

#[test]
fn installed_xml_tracks_edits_and_only_the_winning_handle() {
    let xml = xml_language();
    let json = json_language();
    let root = LanguageFacet::new(Some(probe("root default")));
    let styled = xml
        .configure(None, Some("configured XML"))
        .with_node_props(&[
            root_prop(Some(root.clone())),
            style_tags([
                ("Document/...", vec![HighlightTag::new("meta")]),
                ("OpenTag/TagName", vec![HighlightTag::new("labelName")]),
                ("AttributeValue!", vec![HighlightTag::new("string")]),
            ])
            .unwrap(),
            UNIT_BRACKET_MATCHING_HANDLE.add(|row| {
                (row.name() == "OpenTag").then(|| {
                    let select: codemirror_rs::language::lezer::LrUnitBracketHandle =
                        Arc::new(|node| node.children().find(|child| child.name() == "Attribute"));
                    Some(select)
                })
            }),
        ]);
    let handles = HashMap::from([
        ("xml", xml.utf16_extension()),
        ("xmlClone", xml.clone().utf16_extension()),
        (
            "strictXml",
            xml.configure(Some(true), Some("strict XML"))
                .utf16_extension(),
        ),
        ("styled", styled.utf16_extension()),
        (
            "noRoot",
            xml.configure(None, Some("no XML data"))
                .with_node_props(&[root_prop(None)])
                .utf16_extension(),
        ),
        ("json", json.utf16_extension()),
        (
            "jsonXmlRoot",
            json.configure(None, Some("JSON with XML data"))
                .with_node_props(&[root_prop(Some(xml.data_facet().clone()))])
                .utf16_extension(),
        ),
    ]);
    let first = fixture().find(|row| row["kind"] == "state").unwrap();
    let doc = text(&first["initial"]);
    let slot = Compartment::new();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([
            slot.of(Extension::default()),
            StateConfig::new(&[124, 124], false).into(),
            xml.utf16_data(probe("stock XML")),
            root.of_utf16(probe("root entry")),
            json.utf16_data(probe("JSON")),
            xml.utf16_data(probe("first XML"))
                .with_precedence(Precedence::High),
        ]),
    )
    .unwrap();
    let prefixes: Vec<Vec<u16>> = serde_json::from_value(
        fixture().find(|row| row["kind"] == "prefixes").unwrap()["prefixes"].clone(),
    )
    .unwrap();
    let mut retained = HashMap::new();
    for row in fixture().filter(|row| row["kind"] == "state") {
        let before = xml_syntax_utf16(&state).unwrap();
        let name = &row["name"];
        if row["read"].is_null() {
            let change = row["edit"].as_array().map(|edit| {
                Change::new(
                    edit[0].as_u64().unwrap() as usize..edit[1].as_u64().unwrap() as usize,
                    text(&edit[2]),
                )
            });
            let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), change).unwrap());
            if let Some(at) = row["select"].as_u64() {
                plan.selection = Some(EditorSelection::single(at as usize, at as usize));
            }
            if let Some(install) = row["install"].as_array() {
                plan.effects.push(
                    slot.reconfigure(Extension::group(install.iter().map(|item| {
                        if let Some(name) = item.as_str() {
                            handles[name].clone()
                        } else {
                            handles[item[0].as_str().unwrap()].clone().with_precedence(
                                match item[1].as_str().unwrap() {
                                    "high" => Precedence::High,
                                    "low" => Precedence::Low,
                                    other => panic!("unexpected precedence {other}"),
                                },
                            )
                        }
                    }))),
                );
            }
            let result = plan.apply(&state);
            if let Some(expected) = row["offset"].as_u64() {
                assert!(
                    matches!(result, Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                    ParseError::UnexpectedToken { offset, .. }))) if offset == expected as usize),
                    "{name}: {result:?}"
                );
            } else {
                state = result
                    .unwrap_or_else(|error| panic!("{name}: {error:?}"))
                    .state;
            }
        }
        if let Some(key) = row["keep"].as_str() {
            retained.insert(key.to_owned(), state.clone());
        }
        let current = row["read"].as_str().map_or(&state, |key| &retained[key]);
        let syntax = xml_syntax_utf16(current).unwrap();
        assert_eq!(
            json!(
                before
                    .as_ref()
                    .zip(syntax.as_ref())
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
            ),
            row["sameXml"],
            "{name}: retained tree identity"
        );
        assert_eq!(
            json!(current.text().to_lines()),
            row["lines"],
            "{name}: original lines"
        );
        assert_eq!(
            json!(current.selection().main().head()),
            row["head"],
            "{name}: head"
        );
        assert_eq!(
            json!(current.slice_doc(0..current.text().len()).unwrap()),
            row["rendered"],
            "{name}: rendered text"
        );
        let other = codemirror_rs::language::json::json_syntax_utf16(current).unwrap();
        assert!(syntax.is_none() || other.is_none());
        let view = syntax
            .as_ref()
            .map(|s| (s.language().name(), s.text(), s.tree()))
            .or_else(|| {
                other
                    .as_ref()
                    .map(|s| (s.language().name(), s.text(), s.tree()))
            });
        assert_eq!(
            json!(view.map(|(name, _, _)| name)),
            row["active"],
            "{name}: active"
        );
        if let Some((_, doc, tree)) = view {
            assert_eq!(doc, current.text());
            assert_eq!(rows(tree), row["rows"], "{name}: rows");
        } else {
            assert_eq!(row["rows"], json!([]));
            assert!(unit_highlight_snapshot(current).unwrap().is_none());
        }
        assert_data(current, &row, &prefixes);
        if syntax.is_some() {
            assert_syntax_services(current, &row);
        }
    }
}

#[test]
fn configured_raw_rows_keep_identity_and_unit_ranges_without_changing_bytes() {
    let marker = NodeProp::new();
    let xml = xml_language();
    let configured = xml
        .configure(Some(true), Some("custom"))
        .with_node_props(&[marker.add(|row| (row.name() == "TagName").then_some(17))]);
    assert!(configured != *xml);
    assert!(configured == configured.clone());
    assert!(configured.data_facet() == xml.data_facet());
    let source = "<😀/>";
    let units: Vec<_> = source.encode_utf16().collect();
    for (tree, end, name_end) in [
        (configured.parse_utf16(&units).unwrap(), 5, 3),
        (configured.parse(source).unwrap(), 7, 5),
    ] {
        assert_eq!(tree.root().range(), 0..end);
        let mut name = tree.root();
        for child in [0, 0, 1] {
            name = name.children().nth(child).unwrap();
        }
        assert_eq!(name.name(), "TagName");
        assert_eq!(name.range(), 1..name_end);
        assert_eq!(name.prop(&marker), Some(&17));
    }
    let invalid = Text::from_lines(&[&[60, 0xd800, 62]]).unwrap();
    let result = EditorState::new_with_extensions(
        TextInput::Text(&invalid),
        EditorSelection::single(0, 0),
        configured.utf16_extension(),
    );
    assert!(matches!(
        result,
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset: 1, .. }
        )))
    ));
}
