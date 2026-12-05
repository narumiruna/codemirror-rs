use std::{collections::HashMap, sync::Arc};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, LanguageData,
    language::{
        lezer::{
            LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxTree, unit_highlight_snapshot,
        },
        xml::xml_syntax_utf16,
        yaml::yaml_syntax_utf16,
    },
    language_data::{NativeLanguage, xml_language, yaml_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence,
        StateConfig, Text, TextInput, TransactionPlan, close_brackets::CloseBracketData,
        commands::CommentTokens,
    },
};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/yaml_utf16_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn rows(tree: &SyntaxTree) -> Value {
    let types = tree.configured_node_types().unwrap();
    let mut pending = vec![(0, tree.root())];
    let mut result = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        assert!(std::ptr::eq(
            node.node_type().unwrap(),
            types.get(node.term()).unwrap()
        ));
        let range = node.range();
        result.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(result)
}

fn syntax_error(error: EditError) -> usize {
    match error {
        EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. },
        )) => offset,
        other => panic!("expected a strict syntax error, got {other:?}"),
    }
}

#[test]
fn strict_yaml_rejects_initial_state_at_the_pinned_unit_offset() {
    let header = fixture().next().unwrap();
    let invalid = text(&header["invalid"]);
    let strict = yaml_language().configure(Some(true), None);
    let result = EditorState::new_with_extensions(
        TextInput::Text(&invalid),
        EditorSelection::single(0, 0),
        strict.utf16_extension(),
    );
    assert_eq!(
        json!(syntax_error(result.unwrap_err())),
        header["initialError"]
    );
}

fn assert_data(state: &EditorState, row: &Value, prefixes: &[Vec<u16>]) {
    let yaml = yaml_language();
    let len = state.text().len();
    let positions: Vec<usize> = serde_json::from_value(row["positions"].clone()).unwrap();
    let queries: Vec<_> = positions
        .into_iter()
        .map(|at| {
            [Assoc::Before, Assoc::After].map(|side| {
                let probe = state.language_data_at::<&str>("probe", at, side).unwrap();
                let comments: Vec<_> = state
                    .language_data_at::<CommentTokens>("commentTokens", at, side)
                    .unwrap()
                    .into_iter()
                    .map(|tokens| (tokens.line, tokens.block))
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
                let brackets = state
                    .language_data_at::<CloseBracketData>("closeBrackets", at, side)
                    .unwrap();
                assert!(brackets.is_empty());
                json!({"presence": yaml.is_active_at_utf16(state, at, side).unwrap(),
                "probe": probe, "comments": comments, "indent": indent, "closeBrackets": []})
            })
        })
        .collect();
    assert_eq!(
        json!(queries),
        row["data"],
        "{}: language data",
        row["name"]
    );
    assert!(
        !yaml
            .is_active_at_utf16(state, len + 1, Assoc::After)
            .unwrap()
    );
    let regions: Vec<_> = yaml
        .find_regions_utf16(state)
        .unwrap()
        .into_iter()
        .map(|range| [range.start, range.end])
        .collect();
    assert_eq!(json!(regions), row["regions"], "{}: regions", row["name"]);
}

#[test]
fn synchronous_yaml_replays_the_pinned_lossless_editor() {
    let mut fixture = fixture();
    let header = fixture.next().unwrap();
    let prefixes: Vec<Vec<u16>> = serde_json::from_value(header["prefixes"].clone()).unwrap();
    let probe = |value: &'static str| LanguageData::default().with("probe", value);
    let yaml = yaml_language();
    let xml = xml_language().configure(Some(true), Some("strict XML"));
    let alternate = LanguageFacet::new(Some(probe("alternate default")));
    let root = |facet: Option<LanguageFacet>| {
        LANGUAGE_DATA.add(move |row| row.is_top().then(|| facet.clone()))
    };
    let marker = NodeProp::new();
    let configured = yaml
        .configure(None, Some("configured YAML"))
        .with_node_props(&[
            root(Some(alternate.clone())),
            marker.add(|row| row.is_top().then_some(7)),
        ]);
    let handles = HashMap::from([
        ("stock", yaml.utf16_extension()),
        ("clone", yaml.clone().utf16_extension()),
        (
            "strict",
            yaml.configure(Some(true), Some("strict YAML"))
                .utf16_extension(),
        ),
        ("configured", configured.utf16_extension()),
        (
            "newIdentity",
            configured.configure(None, None).utf16_extension(),
        ),
        (
            "noRoot",
            yaml.configure(None, Some("no YAML data"))
                .with_node_props(&[root(None)])
                .utf16_extension(),
        ),
        ("xml", xml.utf16_extension()),
        (
            "xmlYamlRoot",
            xml.configure(None, Some("XML with YAML data"))
                .with_node_props(&[root(Some(yaml.data_facet().clone()))])
                .utf16_extension(),
        ),
    ]);
    let slot = Compartment::new();
    let separator = Compartment::new();
    let output =
        |units: &[u16]| -> Extension { StateConfig::default().with_line_separator(units).into() };
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text(&header["input"])),
        EditorSelection::single(0, 0),
        Extension::group([
            slot.of(yaml.utf16_extension()),
            separator.of(output(&[124, 124])),
            yaml.utf16_data(probe("stock entry")),
            alternate.of_utf16(probe("alternate entry")),
            xml.utf16_data(probe("XML entry")),
            yaml.utf16_data(probe("stock first"))
                .with_precedence(Precedence::High),
        ]),
    )
    .unwrap();
    let mut retained = HashMap::new();
    for row in fixture {
        let before = yaml_syntax_utf16(&state).unwrap();
        let name = row["name"].as_str().unwrap();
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
                        if let Some(handle) = item.as_str() {
                            handles[handle].clone()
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
            if !row["output"].is_null() {
                let units: Vec<u16> = serde_json::from_value(row["output"].clone()).unwrap();
                plan.effects.push(separator.reconfigure(output(&units)));
            }
            let result = plan.apply(&state);
            if !row["offset"].is_null() {
                assert_eq!(
                    json!(syntax_error(result.unwrap_err())),
                    row["offset"],
                    "{name}"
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
        let syntax = yaml_syntax_utf16(current).unwrap();
        let peer = xml_syntax_utf16(current).unwrap();
        let len = current.text().len();
        let units = current.text().to_units();
        assert!(
            syntax.is_none() || peer.is_none(),
            "{name}: only the winner parses"
        );
        assert_eq!(json!(current.text().to_lines()), row["lines"], "{name}");
        assert_eq!(json!(units), row["units"], "{name}");
        assert_eq!(
            json!(current.slice_doc(0..len).unwrap()),
            row["rendered"],
            "{name}"
        );
        assert_eq!(
            json!(current.selection().main().head()),
            row["head"],
            "{name}"
        );
        let active = syntax
            .as_ref()
            .map(|s| s.language().name())
            .or_else(|| peer.as_ref().map(|s| s.language().name()));
        assert_eq!(json!(active), row["active"], "{name}");
        assert_eq!(
            json!(
                before
                    .as_ref()
                    .zip(syntax.as_ref())
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
            ),
            row["sameYaml"],
            "{name}: snapshot identity"
        );
        if let Some(syntax) = syntax {
            assert_eq!(syntax.text(), current.text());
            let tree = syntax.tree();
            assert_eq!(tree.root().range(), 0..len);
            assert!(!tree.has_incremental_state());
            assert!(std::ptr::eq(
                tree.root().node_type().unwrap(),
                syntax
                    .language()
                    .node_types()
                    .find(|row| row.is_top())
                    .unwrap()
            ));
            assert_eq!(
                tree.root().prop(&marker).copied(),
                (syntax.language().name() == "configured YAML").then_some(7)
            );
            assert_eq!(rows(tree), row["rows"], "{name}: tree");
        } else {
            assert!(row["rows"].is_null(), "{name}");
        }
        let scope = unit_highlight_snapshot(current)
            .unwrap()
            .and_then(|s| s.highlight_context(0..len));
        let kind = if !row["rows"].is_null() {
            Some(NativeLanguage::Yaml)
        } else {
            peer.map(|_| NativeLanguage::Xml)
        };
        assert_eq!(
            scope.map(|s| s.language()),
            kind.map(NativeLanguage::highlight_id),
            "{name}: shared tree"
        );
        assert_data(current, &row, &prefixes);
    }
}
