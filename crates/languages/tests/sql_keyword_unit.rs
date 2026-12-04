use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionSourceResult, PickedCompletion, completion_sources_at,
};
use codemirror_languages::language::sql::{
    SqlDialect, SqlDialectSpec, SqlLanguage, keyword_completion_source_utf16,
    keyword_completion_source_with_utf16, keyword_completion_support_utf16,
};
use codemirror_state::utf16::{
    Compartment, EditorSelection, EditorState, Extension, Text, TextInput, TransactionSpec,
};
use serde_json::{Value, json};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn options(result: &CompletionSourceResult) -> Value {
    Value::Array(
        result
            .options
            .iter()
            .map(|item| {
                json!([
                    item.label,
                    item.kind
                        .as_deref()
                        .map(String::from_utf16)
                        .map(Result::unwrap),
                    item.boost,
                    item.insert
                ])
            })
            .collect(),
    )
}

fn state(text: &Text, pos: usize, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(pos, pos),
        extension,
    )
    .unwrap()
}

#[test]
fn keyword_lists_and_positional_exclusions_match_all_pinned_dialects() {
    for line in include_str!("fixtures/sql_keyword_unit.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let upper = row["upper"].as_bool().unwrap();
        let language = if let Some(dialect) = SqlDialect::from_export(name) {
            dialect.language().clone()
        } else {
            assert_eq!(name, "custom");
            SqlLanguage::define(SqlDialectSpec {
                keywords: "42 2 select custom true",
                types: "decimal select",
                builtin: "fn decimal",
                ..Default::default()
            })
        };
        let source = if name == "custom" {
            keyword_completion_source_with_utf16(&language, upper, |label, kind| {
                let label = units(label);
                let kind = units(kind);
                let mut display = vec![0xd800, 45];
                display.extend_from_slice(&label);
                PickedCompletion::from(&Completion {
                    kind: Some(&kind),
                    insert: Some(&label),
                    boost: Some(4),
                    ..Completion::new(&display)
                })
            })
        } else {
            keyword_completion_source_utf16(&language, upper)
        };
        let ext = language.utf16_extension(false);
        let empty = state(&Text::default(), 0, ext.clone());
        let seed = source(&empty, 0, true).unwrap().unwrap();
        assert_eq!(options(&seed), row["options"], "{name}: ordered options");
        for probe in row["probes"].as_array().unwrap() {
            let lines: Vec<Vec<u16>> = serde_json::from_value(probe["lines"].clone()).unwrap();
            let text =
                Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
            let pos = probe["pos"].as_u64().unwrap() as usize;
            let explicit = probe["explicit"].as_bool().unwrap();
            let editor = state(&text, pos, ext.clone());
            let result = source(&editor, pos, explicit).unwrap();
            let encoded = result.map_or(Value::Null, |result| {
                assert!(Arc::ptr_eq(&seed.options, &result.options));
                let validity = ["", "a_1", "a b"]
                    .map(units)
                    .into_iter()
                    .chain([vec![0xd800, 45], vec![0xd800, 45, 115, 101], vec![0xdc00]])
                    .map(|label| {
                        result.valid_for.as_ref().unwrap()(&label, 0..label.len(), &editor)
                    })
                    .collect::<Vec<_>>();
                json!([result.from, result.to, result.filter, validity])
            });
            assert_eq!(
                encoded,
                probe["result"],
                "{name} at {pos}: {:?}",
                text.to_lines()
            );
        }
    }
}

#[test]
fn independently_installed_keywords_follow_the_active_dialect() {
    let slot = Compartment::new();
    let postgres = SqlDialect::PostgreSql.language();
    let sqlite = SqlDialect::Sqlite.language();
    let text = Text::from_units(&units("sel")).unwrap();
    let before = state(
        &text,
        3,
        Extension::group([
            slot.of(postgres.utf16_extension(false)),
            keyword_completion_support_utf16(postgres, false),
        ]),
    );
    let sources = completion_sources_at(&before, 3).unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0](&before, 3, false).unwrap().unwrap().from, 0);
    let after = before
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(sqlite.utf16_extension(false))],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(completion_sources_at(&after, 3).unwrap().is_empty());
    assert!(Arc::ptr_eq(
        &completion_sources_at(&before, 3).unwrap()[0],
        &sources[0]
    ));
}
