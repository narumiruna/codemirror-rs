use std::sync::Arc;

use codemirror_rs::{
    language::{
        javascript::{JavascriptOptions, javascript_language},
        markdown::{
            MarkdownUnitCodeConfig, MarkdownUnitCodeParser, markdown_utf16_with_code_languages,
        },
    },
    utf16::{
        EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        commands::CommentTokens,
    },
};
use serde_json::Value;

#[test]
fn strict_jsx_and_tsx_in_markdown_keep_numeric_selector_semantics() {
    for line in include_str!("fixtures/markdown_jsx_numeric_side.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let language = MarkdownUnitCodeParser::Javascript(
            javascript_language(JavascriptOptions {
                jsx: true,
                typescript: row["tsx"].as_bool().unwrap(),
            })
            .configure(Some(true), None),
        );
        let parts: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&parts.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                StateConfig::default().with_line_separator(&[58, 58]).into(),
                markdown_utf16_with_code_languages(
                    Default::default(),
                    MarkdownUnitCodeConfig {
                        code_languages: Arc::new([(
                            "jsx".encode_utf16().collect(),
                            language.clone(),
                        )]),
                        default_code_language: Some(language),
                    },
                ),
            ]),
        )
        .unwrap();
        let mut expected = row["data"].as_str().unwrap().chars();
        for at in 0..=doc.len() + 1 {
            for side in row["sides"].as_array().unwrap() {
                let side = side
                    .as_f64()
                    .unwrap_or_else(|| match side.as_str().unwrap() {
                        "Infinity" => f64::INFINITY,
                        "-Infinity" => f64::NEG_INFINITY,
                        text => text.parse().unwrap(),
                    });
                let rows = state
                    .language_data_at_with_side::<CommentTokens>("commentTokens", at, side)
                    .unwrap();
                let actual = match rows.first().and_then(|row| row.block.as_ref()) {
                    Some((open, _)) => match open.as_slice() {
                        [123, 47, 42] => 'X',
                        [47, 42] => 'J',
                        [60, 33, 45, 45] => 'M',
                        other => panic!("unexpected comment prefix {other:?}"),
                    },
                    None => '?',
                };
                assert_eq!(
                    Some(actual),
                    expected.next(),
                    "{} at {at} side {side}",
                    row["name"]
                );
            }
        }
        assert!(expected.next().is_none());
    }
}
