use std::sync::Arc;

use codemirror_rs::{
    Assoc, Precedence,
    language::{
        json::{JsonUnitViewport, json_syntax_utf16},
        lezer::LANGUAGE_DATA,
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
        },
    },
    language_data::{XmlLanguage, json_language, xml_language, yaml_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionPlan,
    },
};
use serde_json::{Value, json};

const SIDES: [Assoc; 2] = [Assoc::Before, Assoc::After];

fn text(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn active_at(state: &EditorState, position: usize, side: Assoc) -> [bool; 3] {
    [
        yaml_language().is_active_at_utf16(state, position, side),
        json_language().is_active_at_utf16(state, position, side),
        xml_language().is_active_at_utf16(state, position, side),
    ]
    .map(Result::unwrap)
}

fn regions(state: &EditorState) -> Value {
    json!(
        [
            yaml_language().find_regions_utf16(state),
            json_language().find_regions_utf16(state),
            xml_language().find_regions_utf16(state),
        ]
        .map(|result| {
            result
                .unwrap()
                .into_iter()
                .map(|range| [range.start, range.end])
                .collect::<Vec<_>>()
        })
    )
}

fn xml_body(body: &str) -> XmlLanguage {
    let facet = match body {
        "xml" => return xml_language().clone(),
        "xml-yaml-data" => Some(yaml_language().data_facet().clone()),
        "xml-no-data" => None,
        _ => panic!("unknown XML parser {body}"),
    };
    xml_language()
        .with_node_props(&[LANGUAGE_DATA.add(move |row| row.is_top().then(|| facet.clone()))])
}

fn wrapper(body: &str) -> Extension {
    match body {
        "yaml" => YamlUnitFrontmatterLanguage::new(|source| yaml_language().parse_utf16(source)),
        "xml" | "xml-yaml-data" | "xml-no-data" => {
            let handle = xml_body(body);
            YamlUnitFrontmatterLanguage::new(move |source| handle.parse_utf16(source))
        }
        "json" => YamlUnitFrontmatterLanguage::new(|source| {
            json_language().parse_utf16(&Text::from_lines(&[source]).unwrap())
        }),
        _ => panic!("unknown parser {body}"),
    }
    .extension()
}

#[test]
fn stock_mounts_match_pinned_presence_and_regions() {
    for line in include_str!("fixtures/yaml_frontmatter_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        // The direct mount replay checks strict failures and the runtime
        // records for the other languages, including their public queries.
        if row["offset"].is_number() || row["runtime"].is_object() {
            continue;
        }
        let name = &row["name"];
        let body = row["body"].as_str().unwrap();
        let body_index = match body {
            "yaml" => 0,
            "json" => 1,
            "xml" => 2,
            _ => panic!("unknown stock body: {body}"),
        };
        let doc = text(&row);
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            wrapper(body),
        )
        .unwrap();
        let expected = row["probe"].as_array().unwrap();
        assert_eq!(expected.len(), doc.len() + 1, "{name}: document length");
        for (position, pair) in expected.iter().enumerate() {
            for (index, side) in SIDES.into_iter().enumerate() {
                let present = active_at(&state, position, side);
                assert_eq!(
                    json!(present[0]),
                    pair[index][1],
                    "{name}: {position} {side:?} YAML"
                );
                assert_eq!(
                    json!(present[body_index]),
                    pair[index][2],
                    "{name}: {position} {side:?} body"
                );
            }
        }
        assert_eq!(regions(&state), row["regions"], "{name}: regions");
        for side in SIDES {
            assert_eq!(active_at(&state, doc.len() + 1, side), [false; 3]);
        }
    }
}

#[test]
fn presence_and_regions_follow_reconfiguration_and_retained_states() {
    let seed: Value = serde_json::from_str(
        include_str!("fixtures/yaml_frontmatter_utf16_state.jsonl")
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let doc = text(&seed);
    let slot = Compartment::new();
    let higher = Compartment::new();
    let initial = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([
            slot.of(wrapper("json")),
            higher
                .of(Extension::default())
                .with_precedence(Precedence::High),
        ]),
    )
    .unwrap();
    let retained = yaml_frontmatter_syntax_utf16(&initial).unwrap().unwrap();
    let mut state = initial.clone();
    for line in include_str!("fixtures/yaml_frontmatter_utf16_presence.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = &row["name"];
        let value = &row["value"];
        let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
        match row["operation"].as_str() {
            None => (),
            Some("body") => {
                plan.effects
                    .push(slot.reconfigure(wrapper(value.as_str().unwrap())));
                state = plan.apply(&state).unwrap().state;
            }
            Some("higher") => {
                let extension = value
                    .as_str()
                    .map_or_else(Extension::default, |body| xml_body(body).utf16_extension());
                plan.effects.push(higher.reconfigure(extension));
                state = plan.apply(&state).unwrap().state;
            }
            Some("edit") => {
                let index = |i: usize| value[i].as_u64().unwrap().try_into().unwrap();
                let units = value[2]
                    .as_str()
                    .unwrap()
                    .encode_utf16()
                    .collect::<Vec<_>>();
                let changes = ChangeSet::of(
                    state.text().len(),
                    [Change::new(
                        index(0)..index(1),
                        state.to_text(&units).unwrap(),
                    )],
                )
                .unwrap();
                state = state.update(&changes, None).unwrap().state;
            }
            Some("retained") => {
                state = initial.clone();
                let syntax = yaml_frontmatter_syntax_utf16(&state).unwrap().unwrap();
                assert!(Arc::ptr_eq(&retained, &syntax));
            }
            op => panic!("unknown operation {op:?}"),
        }
        let mut presence: [[Vec<usize>; 2]; 3] = Default::default();
        for position in 0..=state.text().len() {
            for (i, side) in SIDES.into_iter().enumerate() {
                for (positions, present) in
                    presence.iter_mut().zip(active_at(&state, position, side))
                {
                    if present {
                        positions[i].push(position);
                    }
                }
            }
        }
        assert_eq!(json!(presence), row["presence"], "{name}: active positions");
        assert_eq!(regions(&state), row["regions"], "{name}: regions");
    }
}

#[test]
fn whole_document_json_regions_but_not_presence_precede_viewport_publication() {
    let units: Vec<_> = "[\"😀\"]".encode_utf16().collect();
    let stock = json_language();
    let alternate = stock.with_node_props(&[LANGUAGE_DATA.add(|row| {
        row.is_top()
            .then(|| Some(xml_language().data_facet().clone()))
    })]);
    let losing_wrapper = YamlUnitFrontmatterLanguage::new(|_| panic!("JSON must win"));
    for (handle, expected) in [
        (stock, [false, true, false]),
        (&alternate, [false, false, true]),
    ] {
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            Extension::group([
                handle.viewport_extension_utf16(),
                losing_wrapper.extension(),
            ]),
        )
        .unwrap();
        assert!(json_syntax_utf16(&state).unwrap().is_none());
        assert!(yaml_frontmatter_syntax_utf16(&state).unwrap().is_none());
        let published = JsonUnitViewport::default()
            .force(&state, 3, 100)
            .unwrap()
            .unwrap()
            .state;
        for (state, expected) in [(&state, [false; 3]), (&published, expected)] {
            for side in SIDES {
                for position in [0, 3, units.len()] {
                    assert_eq!(active_at(state, position, side), expected);
                    assert_eq!(
                        handle.is_active_at_utf16(state, position, side).unwrap(),
                        expected[1]
                    );
                }
                assert_eq!(active_at(state, units.len() + 1, side), [false; 3]);
            }
            assert_eq!(regions(state), json!([[], [[0, units.len()]], []]));
        }
    }
}
