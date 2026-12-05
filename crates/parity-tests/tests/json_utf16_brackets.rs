use std::sync::Arc;

use codemirror_rs::{
    Assoc,
    language::{
        json::{JsonUnitBracketHandle, UNIT_BRACKET_MATCHING_HANDLE},
        lezer::{CLOSED_BY, OPENED_BY},
    },
    language_data::json_language,
    utf16::{
        EditorSelection, EditorState, Extension, Text, TextInput,
        commands::{cursor_matching_bracket, select_matching_bracket},
        language::{BracketConfig, match_brackets},
    },
};
use serde_json::{Value, json};

#[test]
fn json_unit_brackets_follow_configured_nodes_handles_and_plain_scan() {
    for line in include_str!("fixtures/json_utf16_brackets.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let language = json_language();
        let extension = match row["mode"].as_str() {
            Some("plain") => Extension::default(),
            Some(mode @ ("array" | "number")) => {
                let (name, handle): (&str, JsonUnitBracketHandle) = if mode == "array" {
                    (
                        "Array",
                        Arc::new(|node| {
                            node.children().find(|child| child.node_type().is("Number"))
                        }),
                    )
                } else {
                    (
                        "Number",
                        Arc::new(|node| (node.range().start != 5).then_some(node)),
                    )
                };
                language
                    .with_node_props(&[
                        CLOSED_BY.add(move |row| row.is(name).then(|| vec![name.into()])),
                        OPENED_BY.add(move |row| row.is(name).then(|| vec![name.into()])),
                        UNIT_BRACKET_MATCHING_HANDLE
                            .add(move |row| row.is(name).then(|| Some(handle.clone()))),
                    ])
                    .utf16_extension()
            }
            _ => language.utf16_extension(),
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap();
        let pairs: Option<Vec<u16>> = serde_json::from_value(row["brackets"].clone()).unwrap();
        let config = BracketConfig {
            brackets: pairs.as_deref().unwrap_or_default(),
            max_scan_distance: row["distance"].as_u64().unwrap_or_default() as usize,
            ..Default::default()
        };
        for at in 0..=text.len() {
            for (i, direction) in [Assoc::After, Assoc::Before].into_iter().enumerate() {
                let found = match_brackets(&state, at, direction, config)
                    .unwrap()
                    .map(|m| {
                        json!([
                            [m.start.start, m.start.end],
                            m.end.map(|range| [range.start, range.end]),
                            m.matched
                        ])
                    });
                assert_eq!(
                    json!(found),
                    row["queries"][at][i],
                    "{} at {at} {direction:?}",
                    row["name"]
                );
            }
            let selected = state
                .update_specs(&[], Some(EditorSelection::single(0, at)))
                .unwrap()
                .state;
            let commands = [
                cursor_matching_bracket(&selected),
                select_matching_bracket(&selected),
            ];
            let actual = commands.map(|result| {
                result.unwrap().map(|plan| {
                    let range = plan.selection.as_ref().unwrap().main();
                    (
                        range.anchor(),
                        range.head(),
                        plan.scroll_into_view,
                        plan.doc_changed(),
                    )
                })
            });
            assert_eq!(
                json!(actual),
                row["commands"][at],
                "{}: command at {at}",
                row["name"]
            );
        }
    }
}
