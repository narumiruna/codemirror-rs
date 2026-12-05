use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::{CompletionSource, completion_sources_at};
use codemirror_languages::language::{
    angular::{angular_extension, angular_utf16_extension},
    css::utf16::css_completion_source,
    html::utf16::html_completion_source,
    javascript::utf16::{keyword_completion_source, local_completion_source},
};
use codemirror_state::{
    Assoc,
    utf16::{EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn id(source: &CompletionSource) -> &'static str {
    [
        ("html", html_completion_source()),
        ("fixed", keyword_completion_source(false)),
        ("local", local_completion_source()),
        ("css", css_completion_source()),
    ]
    .into_iter()
    .find_map(|(id, stock)| Arc::ptr_eq(stock, source).then_some(id))
    .expect("stock source")
}

#[test]
fn stock_angular_completion_matches_pinned_mixed_sources() {
    let mut lines = include_str!("fixtures/angular_completion_utf16.jsonl").lines();
    let fixture: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let validity: Vec<Vec<u16>> = serde_json::from_value(fixture["validity"].clone()).unwrap();
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let pos = row["pos"].as_u64().unwrap() as usize;
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let language = if row["bare"].as_bool().unwrap() {
            angular_utf16_extension()
        } else {
            angular_extension()
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(pos, pos),
            Extension::group([
                language,
                StateConfig::default().with_line_separator(&[124]).into(),
            ]),
        )
        .unwrap();
        let before = completion_sources_at(&state, pos).unwrap();
        let after = state
            .language_data_at("autocomplete", pos, Assoc::After)
            .unwrap();
        let sides = [&before, &after].map(|sources| sources.iter().map(id).collect::<Vec<_>>());
        assert_eq!(json!(sides), row["sides"], "{name}: sources");
        for (index, source) in before.iter().enumerate() {
            for (i, explicit) in [false, true].into_iter().enumerate() {
                let context = format!("{name}: {}, explicit {explicit}", id(source));
                let expected = &row["results"][index][i];
                let result = source(&state, pos, explicit).unwrap();
                assert_eq!(result.is_none(), expected.is_null(), "{context}: presence");
                let Some(result) = result else { continue };
                let valid = result.valid_for.as_ref().map(|valid| {
                    validity
                        .iter()
                        .map(|units| valid(units, 0..units.len(), &state))
                        .collect::<Vec<_>>()
                });
                assert_eq!(
                    json!([
                        result.from,
                        result.to,
                        expected[2],
                        result.filter,
                        result.commit_characters,
                        valid
                    ]),
                    *expected,
                    "{context}: result metadata"
                );
                let options = fixture["catalogs"][expected[2].as_u64().unwrap() as usize]
                    .as_array()
                    .unwrap();
                assert_eq!(
                    result.options.len(),
                    options.len(),
                    "{context}: option count"
                );
                for (index, (item, option)) in result.options.iter().zip(options).enumerate() {
                    let kind = item
                        .kind
                        .as_deref()
                        .map(|kind| String::from_utf16(kind).unwrap());
                    let apply = if item.snippet.is_some() {
                        json!(true)
                    } else {
                        json!(item.insert)
                    };
                    assert_eq!(
                        json!([
                            item.label,
                            kind,
                            item.detail,
                            apply,
                            item.boost,
                            item.commit_characters
                        ]),
                        *option,
                        "{context}: option {index}"
                    );
                }
            }
        }
    }
}
