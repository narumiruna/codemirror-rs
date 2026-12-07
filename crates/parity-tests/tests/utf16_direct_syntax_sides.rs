use std::sync::{Arc, Mutex};

use codemirror_rs::{
    LanguageData,
    language::{
        javascript::{JavascriptOptions, javascript_language, javascript_syntax_utf16},
        wast::{
            UNIT_SUBLANGUAGES, WastDataFacet, WastSublanguageMode, WastUnitSublanguage,
            WastUnitViewport,
        },
    },
    language_data::wast_language,
    utf16::{EditorSelection, EditorState, Text, TextInput, commands::CommentTokens},
};
use serde_json::{Value, json};

#[test]
fn direct_lossless_syntax_uses_pinned_numeric_sides_for_sublanguages() {
    for line in include_str!("fixtures/utf16_direct_syntax_sides.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let strict = row["strict"].as_bool();
        let observed = Arc::new(Mutex::new(None));
        let extension = if mode == "wast" {
            let rule = WastUnitSublanguage::new(
                WastSublanguageMode::Extend,
                WastDataFacet::new(Some(LanguageData::default().with("probe", "sub"))),
                {
                    let observed = observed.clone();
                    move |node, _| {
                        let span = node.range();
                        *observed.lock().unwrap() =
                            Some(json!([node.name(), span.start, span.end]));
                        true
                    }
                },
            );
            let language = wast_language().configure(strict, None).with_node_props(&[
                UNIT_SUBLANGUAGES.add(move |row| row.is_top().then(|| vec![rule.clone()])),
            ]);
            if strict == Some(true) {
                language.viewport_extension_utf16()
            } else {
                language.utf16_extension()
            }
        } else {
            javascript_language(JavascriptOptions {
                jsx: mode != "js",
                typescript: mode == "tsx",
            })
            .configure(strict, None)
            .utf16_extension()
        };
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let starting = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap();
        let state = if mode == "wast" && strict == Some(true) {
            WastUnitViewport::default()
                .force(&starting, text.len(), 4096)
                .unwrap()
                .unwrap()
                .state
        } else {
            starting
        };
        let mut samples = row["samples"].as_array().unwrap().iter().peekable();
        let mut current = None;
        for at in 0..=text.len() + 1 {
            if samples.peek().is_some_and(|row| row[0] == at) {
                current = Some(&samples.next().unwrap()[1]);
            }
            for (index, side) in row["sides"].as_array().unwrap().iter().enumerate() {
                let side = side.as_str().unwrap();
                let number = match side {
                    "Infinity" => f64::INFINITY,
                    "-Infinity" => f64::NEG_INFINITY,
                    _ => side.parse().unwrap(),
                };
                let actual = if mode == "wast" {
                    assert_eq!(
                        state
                            .language_data_at_with_side::<&str>("probe", at, number)
                            .unwrap(),
                        ["sub"]
                    );
                    observed.lock().unwrap().take().unwrap()
                } else {
                    json!(
                        state
                            .language_data_at_with_side::<CommentTokens>(
                                "commentTokens",
                                at,
                                number
                            )
                            .unwrap()
                            .iter()
                            .map(|tokens| {
                                match tokens.block.as_ref().unwrap().0.as_slice() {
                                    [123, 47, 42] => 'X',
                                    [47, 42] => 'J',
                                    other => panic!("unexpected comment marker: {other:?}"),
                                }
                            })
                            .collect::<String>()
                    )
                };
                assert_eq!(
                    actual,
                    current.unwrap()[index],
                    "{mode}, position {at}, side {side}"
                );
            }
        }
        assert!(samples.next().is_none());
        if let Some(cold) = row["cold"].as_bool() {
            let syntax = javascript_syntax_utf16(&state).unwrap().unwrap();
            let raw = syntax.tree().raw();
            if cold || raw.cold_name_at(0, 1.0).is_some() {
                for (pos, names) in row["names"].as_array().unwrap().iter().enumerate() {
                    for (side, name) in [-1.0, 0.0, 1.0].into_iter().zip(names.as_array().unwrap())
                    {
                        assert_eq!(
                            raw.cold_name_at(pos, side),
                            name.as_str(),
                            "{mode} packed name at {pos}/{side}"
                        );
                    }
                }
            }
        }
    }
}
