use std::sync::Arc;

use codemirror_rs::{
    Assoc,
    language::{
        lezer::{LrUnitBracketContextHandle, UNIT_BRACKET_MATCHING_CONTEXT_HANDLE},
        utf16::{BracketConfig, match_brackets},
        yaml::YamlUnitViewport,
    },
    language_data::yaml_language,
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionSpec,
        close_brackets::{close_brackets, insert_bracket},
    },
};
use serde_json::{Value, json};

#[test]
fn active_yaml_brackets_and_quote_input_match_the_pin() {
    for row in include_str!("fixtures/yaml_utf16_brackets.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let name = &case["name"];
        let lines: Vec<Vec<u16>> = serde_json::from_value(case["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let language = if case["ancestorHandles"] == true {
            let parent: LrUnitBracketContextHandle = Arc::new(|context| context.parent());
            let grandparent: LrUnitBracketContextHandle =
                Arc::new(|context| context.ancestors().iter().rev().nth(1).copied());
            yaml_language()
                .with_node_props(&[
                    UNIT_BRACKET_MATCHING_CONTEXT_HANDLE.add(move |row| match row.name() {
                        "}" => Some(Some(parent.clone())),
                        "]" => Some(Some(grandparent.clone())),
                        _ => None,
                    }),
                ])
                .utf16_extension()
        } else {
            yaml_language().utf16_extension()
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                language,
                StateConfig::new(&[124, 124], false).into(),
                close_brackets(),
            ]),
        )
        .unwrap();
        for probe in case["matches"].as_array().unwrap() {
            let at = serde_json::from_value(probe[0].clone()).unwrap();
            let side = if probe[1] == 1 {
                Assoc::After
            } else {
                Assoc::Before
            };
            let config = BracketConfig {
                max_scan_distance: serde_json::from_value(probe[2].clone()).unwrap(),
                ..Default::default()
            };
            let found = match_brackets(&state, at, side, config).unwrap();
            let found = found.map(|m| {
                json!([
                    m.start.start,
                    m.start.end,
                    m.end.as_ref().map(|r| r.start),
                    m.end.map(|r| r.end),
                    m.matched,
                ])
            });
            assert_eq!(
                json!(found),
                probe[3],
                "{name}: bracket {at} {side:?} {config:?}"
            );
        }
        for probe in case["quotes"].as_array().unwrap() {
            let at = serde_json::from_value(probe[0].clone()).unwrap();
            let token: Vec<u16> = serde_json::from_value(probe[1].clone()).unwrap();
            let cursor = state
                .prepare_transaction(&[TransactionSpec {
                    selection: Some(&EditorSelection::single(at, at)),
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
            let found = insert_bracket(&cursor, &token).unwrap().map(|plan| {
                let accepted = plan.apply(&cursor).unwrap().state;
                json!([
                    accepted.text().to_lines(),
                    accepted.selection().main().head()
                ])
            });
            assert_eq!(json!(found), probe[2], "{name}: quote {at}");
        }
    }
}

#[test]
fn detached_yaml_stops_supplying_bracket_syntax_but_retained_state_keeps_it() {
    let units = "[\"x ]\", 1]".encode_utf16().collect::<Vec<_>>();
    let scope = Compartment::new();
    let before = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        scope.of(yaml_language().utf16_extension()),
    )
    .unwrap();
    let current = before
        .prepare_transaction(&[TransactionSpec {
            effects: &[scope.reconfigure(Extension::default())],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(paired_end(&before), Some(units.len() - 1..units.len()));
    assert_eq!(paired_end(&current), Some(4..5));
}

#[test]
fn private_yaml_viewport_work_does_not_supply_bracket_syntax() {
    let units = "[\"x ]\", 1]".encode_utf16().collect::<Vec<_>>();
    let cold = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        yaml_language().viewport_extension_utf16(),
    )
    .unwrap();
    let mut viewport = YamlUnitViewport::default();
    let (_, ready) = viewport.ensure(&cold, units.len(), 1000).unwrap();
    assert!(ready.is_some());
    assert_eq!(paired_end(&cold), Some(4..5));
    let plan = viewport.publication_plan(&cold).unwrap().unwrap();
    let published = plan.apply(&cold).unwrap().state;
    assert_eq!(paired_end(&published), Some(units.len() - 1..units.len()));
    assert_eq!(paired_end(&cold), Some(4..5));
}

fn paired_end(state: &EditorState) -> Option<std::ops::Range<usize>> {
    match_brackets(state, 0, Assoc::After, BracketConfig::default())
        .unwrap()
        .unwrap()
        .end
}
