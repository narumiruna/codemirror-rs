use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSource, CompletionSourceResult, completion_sources_at,
};
use codemirror_languages::language::{
    css::utf16::css_completion_source,
    html::utf16::html_completion_source,
    javascript::utf16::{keyword_completion_source, local_completion_source},
    vue::{vue_extension, vue_utf16_extension},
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

fn check_result(
    result: Option<CompletionSourceResult>,
    expected: &Value,
    fixture: &Value,
    validity: &[Vec<u16>],
    state: &EditorState,
    context: &str,
) {
    let Some(result) = result else {
        assert!(
            expected.is_null(),
            "{context}: no result, expected {expected}"
        );
        return;
    };
    assert!(
        !expected.is_null(),
        "{context}: unexpected result at {}",
        result.from
    );
    assert_eq!(json!(result.from), expected[0], "{context}: from");
    assert_eq!(json!(result.to), expected[1], "{context}: to");
    assert_eq!(json!(result.filter), expected[3], "{context}: filter");
    assert_eq!(
        json!(result.commit_characters),
        expected[4],
        "{context}: commit characters"
    );
    let actual = result.valid_for.as_ref().map(|valid| {
        validity
            .iter()
            .map(|units| valid(units, 0..units.len(), state))
            .collect::<Vec<_>>()
    });
    assert_eq!(json!(actual), expected[5], "{context}: validity");
    let catalog = fixture["catalogs"][expected[2].as_u64().unwrap() as usize]
        .as_array()
        .unwrap();
    assert_eq!(
        result.options.len(),
        catalog.len(),
        "{context}: option count"
    );
    for (item, expected) in result.options.iter().zip(catalog) {
        let kind = item
            .kind
            .as_deref()
            .map(String::from_utf16)
            .map(Result::unwrap);
        let apply = if item.snippet.is_some() {
            json!(true)
        } else {
            json!(item.insert)
        };
        assert_eq!(
            json!([item.label, kind, item.detail, apply, item.boost]),
            *expected,
            "{context}: option"
        );
    }
}

#[test]
fn stock_vue_completion_matches_pinned_mixed_sources() {
    let mut lines = include_str!("fixtures/vue_completion_utf16.jsonl").lines();
    let fixture: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let validity: Vec<Vec<u16>> = serde_json::from_value(fixture["validity"].clone()).unwrap();
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let bare = row["bare"].as_bool().unwrap();
        let pos = row["pos"].as_u64().unwrap() as usize;
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(pos, pos),
            Extension::group([
                if bare {
                    vue_utf16_extension()
                } else {
                    vue_extension()
                },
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
                let result = source(&state, pos, explicit).unwrap();
                check_result(
                    result,
                    &row["results"][index][i],
                    &fixture,
                    &validity,
                    &state,
                    &format!("{name}: {}, explicit {explicit}", id(source)),
                );
            }
        }
    }
}
