//! Replay direct mounted bracket queries from pinned `yamlFrontmatter`.

use std::sync::Arc;

use codemirror_rs::{
    Assoc,
    language::{
        lezer::{LrUnitBracketContextHandle, NodeProp, UNIT_BRACKET_MATCHING_CONTEXT_HANDLE},
        utf16::{BracketConfig, match_brackets},
        yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
    },
    language_data::{json_language, xml_language, yaml_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionPlan,
    },
};
use serde_json::{Value, json};

fn wrapper(body: &str) -> Extension {
    match body {
        "xml" => YamlUnitFrontmatterLanguage::new(|source| xml_language().parse_utf16(source)),
        "xml-handle" => {
            let handle: LrUnitBracketContextHandle = Arc::new(|context| {
                assert!(
                    context
                        .ancestors()
                        .iter()
                        .all(|n| n.same_tree(context.node()))
                );
                context
                    .parent()?
                    .children()
                    .find(|n| n.name() == "OpenTag")?
                    .children()
                    .find(|n| n.name() == "Attribute")?
                    .children()
                    .find(|n| n.name() == "AttributeValue")
            });
            let xml = xml_language().with_node_props(&[UNIT_BRACKET_MATCHING_CONTEXT_HANDLE
                .add(move |row| row.is("OpenTag").then(|| Some(handle.clone())))]);
            YamlUnitFrontmatterLanguage::new(move |source| xml.parse_utf16(source))
        }
        "yaml" => YamlUnitFrontmatterLanguage::new(|source| yaml_language().parse_utf16(source)),
        "yaml-distinct-row" => {
            let yaml = yaml_language().with_node_props(&[
                NodeProp::new().add(|row| row.is("QuotedLiteral").then_some(true))
            ]);
            YamlUnitFrontmatterLanguage::new(move |source| yaml.parse_utf16(source))
        }
        "json" => YamlUnitFrontmatterLanguage::new(|source| {
            json_language().parse_utf16(&Text::from_lines(&[source]).unwrap())
        }),
        _ => unreachable!("unknown body {body}"),
    }
    .extension()
}

#[test]
fn direct_mounted_brackets_follow_the_pin_in_exact_utf16_coordinates() {
    let slot = Compartment::new();
    let mut state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let mut body = "".to_owned();
    let mut failures = Vec::new();
    for line in include_str!("fixtures/yaml_frontmatter_utf16_brackets.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let step = row["step"].as_str().unwrap();
        let next_body = row["body"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        if row["reset"] == true {
            let doc =
                Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
            state = EditorState::new_with_extensions(
                TextInput::Text(&doc),
                EditorSelection::single(0, 0),
                slot.of(wrapper(next_body)),
            )
            .unwrap();
        } else {
            let changes = if let Some(edit) = row["edit"].as_array() {
                let to = serde_json::from_value(edit[0].clone()).unwrap();
                let insert: Vec<u16> = serde_json::from_value(edit[1].clone()).unwrap();
                vec![Change::new(0..to, state.to_text(&insert).unwrap())]
            } else {
                Vec::new()
            };
            let mut plan =
                TransactionPlan::new(ChangeSet::of(state.text().len(), changes).unwrap());
            if body != next_body {
                plan.effects.push(slot.reconfigure(wrapper(next_body)));
            }
            state = plan.apply(&state).unwrap().state;
        }
        body = next_body.to_owned();
        assert_eq!(state.text().to_lines(), lines, "{step}");
        for probe in row["matches"].as_array().unwrap() {
            let pos = serde_json::from_value(probe[1].clone()).unwrap();
            let side = if probe[2] == 1 {
                Assoc::After
            } else {
                Assoc::Before
            };
            let brackets: Vec<u16> = serde_json::from_value(probe[4].clone()).unwrap();
            let config = BracketConfig {
                brackets: &brackets,
                max_scan_distance: serde_json::from_value(probe[3].clone()).unwrap(),
                ..Default::default()
            };
            let hit = match_brackets(&state, pos, side, config).unwrap();
            let range = |r: std::ops::Range<usize>| [r.start, r.end];
            let actual = json!(hit.map(|m| (range(m.start), m.end.map(range), m.matched)));
            if actual != probe[5] {
                failures.push(format!(
                    "{step}: {} at {pos} {side:?}: expected {}, got {actual}",
                    probe[0], probe[5]
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
