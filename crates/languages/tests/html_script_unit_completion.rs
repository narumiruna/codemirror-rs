use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::{CompletionSourceResult, completion_sources_at};
use codemirror_languages::language::{
    html::html_language,
    javascript::utf16::{local_completion_source, local_completion_support},
};
use codemirror_state::utf16::{EditorSelection, EditorState, Extension, Text, TextInput};
use serde_json::{Value, json};

fn encoded(result: Option<CompletionSourceResult>, state: &EditorState) -> Value {
    let Some(result) = result else {
        return Value::Null;
    };
    let options: Vec<_> = result
        .options
        .iter()
        .map(|item| {
            json!([
                item.label,
                item.kind
                    .as_deref()
                    .map(String::from_utf16)
                    .map(Result::unwrap)
            ])
        })
        .collect();
    let validity = [
        vec![],
        vec![102, 111, 111],
        vec![120, 0xd83d, 0xde00],
        vec![120, 32, 121],
        vec![0xd800],
    ]
    .map(|units| result.valid_for.as_ref().unwrap()(&units, 0..units.len(), state));
    json!([result.from, result.to, options, validity])
}

#[test]
fn local_completion_uses_the_mounted_script_scope_and_absolute_ranges() {
    let source = local_completion_source();
    for line in include_str!("fixtures/html_script_unit_completion.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let pos = row["pos"].as_u64().unwrap() as usize;
        let extension = Extension::group([
            html_language().with_stock_mounts().utf16_extension(),
            if row["support"] == true {
                local_completion_support()
            } else {
                Extension::default()
            },
        ]);
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(pos, pos),
            extension,
        )
        .unwrap();
        let registered = completion_sources_at(&state, pos)
            .unwrap()
            .iter()
            .any(|candidate| Arc::ptr_eq(source, candidate));
        assert_eq!(json!(registered), row["registered"], "{}", row["name"]);
        let actual =
            [false, true].map(|explicit| encoded(source(&state, pos, explicit).unwrap(), &state));
        assert_eq!(json!(actual), row["results"], "{}", row["name"]);
    }
}
