use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Assoc, LanguageData,
    language::wast::{
        LANGUAGE_DATA, SUBLANGUAGES, UNIT_SUBLANGUAGES, WastDataFacet, WastSublanguage,
        WastSublanguageMode::{Extend, Replace},
        WastUnitSublanguage, wast_syntax_utf16,
    },
    language_data::{json_language, wast_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence,
        StateConfig, StateField, Text, TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn scope(value: &'static str) -> LanguageData {
    LanguageData::default().with("scope", value)
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn wast_unit_data_matches_pinned_positions_and_provider_order() {
    let stock = wast_language();
    let json_language = json_language();
    let root = WastDataFacet::new(Some(scope("root-default")));
    let sub = WastDataFacet::new(Some(scope("sub-default")));
    let replace = WastDataFacet::new(None);
    let trace = Arc::new(Mutex::new(Vec::new()));
    let rules = vec![
        WastUnitSublanguage::new(Extend, sub.clone(), {
            let trace = trace.clone();
            move |node, state| {
                let range = node.range();
                let name = node.name();
                let text = state.text().slice_units(range.clone(), &[10]).unwrap();
                let literal = matches!(name, "String" | "LineComment");
                trace.lock().unwrap().push(json!([
                    name,
                    range.start,
                    range.end,
                    if literal { text.as_slice() } else { &[] }
                ]));
                match name {
                    "Keyword" => {
                        text.iter().copied().eq("module".encode_utf16())
                            && state.selection().main().head() == 0
                    }
                    "String" => text.windows(2).any(|pair| pair == [0xd83e, 0xdd80]),
                    "LineComment" => text.contains(&0xd800),
                    _ => false,
                }
            }
        }),
        WastUnitSublanguage::new(Replace, replace.clone(), |node, _| node.name() == "Keyword"),
        WastUnitSublanguage::new(Extend, sub.clone(), |node, _| {
            assert_ne!(node.name(), "Keyword", "the first match stops the search");
            false
        }),
    ];
    let with_root = |facet: Option<WastDataFacet>| {
        LANGUAGE_DATA.add(move |row| row.is_top().then(|| facet.clone()))
    };
    let configured = stock.with_node_props(&[
        UNIT_SUBLANGUAGES.add(move |row| row.is_top().then(|| rules.clone())),
        with_root(Some(root.clone())),
    ]);
    let no_root = configured.with_node_props(&[with_root(None)]);
    let empty_root = configured.with_node_props(&[with_root(Some(WastDataFacet::new(None)))]);
    let inactive_rule = WastUnitSublanguage::new(Replace, replace.clone(), |_, _| {
        panic!("inactive WAST rule executed")
    });
    let inactive = stock.with_node_props(&[
        UNIT_SUBLANGUAGES.add(move |row| row.is_top().then(|| vec![inactive_rule.clone()]))
    ]);

    let mut rows = include_str!("fixtures/wast_utf16_data.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .peekable();
    let lines: Vec<Vec<u16>> =
        serde_json::from_value(rows.peek().unwrap()["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let parser = Compartment::new();
    let extras = Compartment::new();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default().with_line_separator(&[58, 58]).into(),
            parser.of(Extension::default()),
            extras.of(Extension::default()),
            root.of_utf16(scope("root-low")),
            root.of_utf16(scope("root-high"))
                .with_precedence(Precedence::High),
            sub.of_utf16(scope("sub-input")),
            stock.utf16_data(scope("stock-input")),
            json_language.utf16_data(scope("json-input")),
        ]),
    )
    .unwrap();
    let mut retained = None;
    for row in rows {
        let step = row["step"].as_str().unwrap();
        if row["retained"] == true {
            state = retained.take().unwrap();
        } else {
            let mut effects = Vec::new();
            if let Some(install) = row["install"].as_array() {
                effects.push(
                    parser.reconfigure(Extension::group(install.iter().map(|name| {
                        let label = name.as_str().unwrap_or_else(|| name[0].as_str().unwrap());
                        let extension = match label {
                            "configured" => configured.utf16_extension(),
                            "noRoot" => no_root.utf16_extension(),
                            "emptyRoot" => empty_root.utf16_extension(),
                            "inactive" => inactive.utf16_extension(),
                            "json" => json_language.utf16_extension(),
                            _ => panic!("unknown handle {label}"),
                        };
                        if name[1] == "high" {
                            extension.with_precedence(Precedence::High)
                        } else {
                            extension
                        }
                    }))),
                );
            }
            if row["replacement"] == true {
                effects.push(extras.reconfigure(replace.of_utf16(scope("replace-input"))));
            }
            let change = (row["removeLone"] == true).then(|| {
                let lone = state
                    .text()
                    .to_units()
                    .iter()
                    .position(|&unit| unit == 0xd800)
                    .unwrap();
                Change::new(lone..lone + 1, Text::default())
            });
            let head = number(&row["head"]);
            let plan = TransactionPlan {
                effects,
                selection: (head != state.selection().main().head())
                    .then(|| EditorSelection::single(head, head)),
                ..TransactionPlan::new(ChangeSet::of(state.text().len(), change).unwrap())
            };
            let previous = wast_syntax_utf16(&state).unwrap();
            state = plan.apply(&state).unwrap().state;
            if step == "selection only" {
                assert!(Arc::ptr_eq(
                    &previous.unwrap(),
                    &wast_syntax_utf16(&state).unwrap().unwrap()
                ));
            }
        }
        assert!(trace.lock().unwrap().is_empty(), "{step}: rules are lazy");
        assert!(
            state
                .language_data_objects(state.text().len() + 1, Assoc::After)
                .unwrap()
                .is_empty()
        );
        for probe in row["probes"].as_array().unwrap() {
            let pos = number(&probe["pos"]);
            let side = if probe["side"] == -1 {
                Assoc::Before
            } else {
                Assoc::After
            };
            let actual = state.language_data_at::<&str>("scope", pos, side).unwrap();
            assert_eq!(json!(actual), probe["data"], "{step} at {pos} {side:?}");
            let actual = std::mem::take(&mut *trace.lock().unwrap());
            assert_eq!(json!(actual), probe["trace"], "{step} at {pos} {side:?}");
        }
        if step == "both sides" {
            retained = Some(state.clone());
        }
    }
}

#[test]
fn byte_and_unit_rules_are_separate_and_unit_rules_see_the_result_context() {
    let unit = WastUnitSublanguage::new(
        Replace,
        WastDataFacet::new(Some(scope("unit"))),
        |node, state| node.name() == "Keyword" && state.selection().main().head() == 0,
    );
    let non_root = WastUnitSublanguage::new(Replace, WastDataFacet::new(None), |_, _| {
        panic!("only the root supplies unit rules")
    });
    let byte = WastSublanguage::new(
        Replace,
        WastDataFacet::new(Some(scope("byte"))),
        |node, state| {
            node.kind().name() == "Keyword" && state.text().slice(node.range()) == Some("module")
        },
    );
    let language = wast_language().with_node_props(&[
        UNIT_SUBLANGUAGES.add(move |row| match row.name() {
            "Module" => Some(vec![unit.clone()]),
            "App" => Some(vec![non_root.clone()]),
            _ => None,
        }),
        SUBLANGUAGES.add(move |row| row.is_top().then(|| vec![byte.clone()])),
    ]);
    let source = "(module)";
    let byte_state =
        codemirror_rs::EditorState::with_extensions(source, language.extension()).unwrap();
    assert_eq!(
        byte_state.language_data_at::<&str>("scope", 2, Assoc::After),
        ["byte"]
    );

    let observed = StateField::new(
        |state| state.language_data_at::<&str>("scope", 2, Assoc::After),
        |_, update| {
            update
                .state()
                .language_data_at::<&str>("scope", 2, Assoc::After)
        },
    );
    let text = Text::from_lines(&[&source.encode_utf16().collect::<Vec<_>>()]).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([(&observed).into(), language.utf16_extension()]),
    )
    .unwrap();
    assert_eq!(
        state.field(&observed).unwrap().unwrap().as_slice(),
        ["unit"]
    );
    let plan = TransactionPlan {
        selection: Some(EditorSelection::single(1, 1)),
        ..TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap())
    };
    let next = plan.apply(&state).unwrap().state;
    assert!(next.field(&observed).unwrap().unwrap().is_empty());
    assert_eq!(
        state.field(&observed).unwrap().unwrap().as_slice(),
        ["unit"]
    );
}
