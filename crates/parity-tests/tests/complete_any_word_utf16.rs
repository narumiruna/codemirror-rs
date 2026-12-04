use std::sync::Arc;

use codemirror_rs::{
    LanguageData,
    autocomplete::utf16::complete_any_word,
    utf16::{EditorSelection, EditorState, Text, TextInput, language_data_provider},
};
use serde_json::{Value, json};

#[test]
fn positional_alphabet_and_exact_unit_matches_follow_the_pin() {
    for line in include_str!("fixtures/complete_any_word_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let large = row["lines"].is_null();
        let lines: Vec<Vec<u16>> = if large {
            vec![
                (0..2100)
                    .map(|i| format!("w{i}"))
                    .collect::<Vec<_>>()
                    .join(" ")
                    .encode_utf16()
                    .collect(),
            ]
        } else {
            serde_json::from_value(row["lines"].clone()).unwrap()
        };
        let extras: Vec<Vec<u16>> = serde_json::from_value(row["extras"].clone()).unwrap();
        let data: Vec<_> = extras
            .into_iter()
            .map(|units| Arc::new(LanguageData::default().with("wordChars", units)))
            .collect();
        let pos = row["position"].as_u64().unwrap() as usize;
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let editor = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(pos, pos),
            language_data_provider(move |_, _, _| data.clone()),
        )
        .unwrap();
        let result = complete_any_word()(&editor, pos, row["explicit"].as_bool().unwrap()).unwrap();
        let output = result.map_or(Value::Null, |result| {
            let options: Vec<_> = result
                .options
                .iter()
                .map(|item| {
                    json!([
                        item.label,
                        String::from_utf16(item.kind.as_ref().unwrap()).unwrap()
                    ])
                })
                .collect();
            let options = if large {
                json!([options.len(), &options[..4], &options[options.len() - 4..]])
            } else {
                json!(options)
            };
            assert!(result.filter);
            let samples: Vec<Vec<u16>> = serde_json::from_value(row["samples"].clone()).unwrap();
            let valid = samples
                .iter()
                .map(|text| result.valid_for.as_ref().unwrap()(text, 0..text.len(), &editor))
                .collect::<Vec<_>>();
            json!([result.from, result.to, options, valid])
        });
        assert_eq!(output, row["output"], "{}", row["name"]);
    }
}
