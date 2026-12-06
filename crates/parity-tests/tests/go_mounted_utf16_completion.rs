use std::sync::Arc;

use codemirror_rs::{
    Assoc,
    autocomplete::utf16::{CompletionSourceResult, completion_sources_at},
    language::{
        go::utf16::{CompletionSource, completion_support, local_completion_source},
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser,
            markdown_utf16_with_code_languages,
        },
        yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
    },
    language_data::{go_language, json_language},
    utf16::{ChangeSpec, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn replay(state: &EditorState, queries: &Value, name: &str) {
    for query in queries.as_array().unwrap() {
        let at = query["at"].as_u64().unwrap() as usize;
        let mut installed = completion_sources_at(state, at).unwrap();
        let legacy: Vec<CompletionSource> = state
            .language_data_at("autocomplete", at, Assoc::Before)
            .unwrap();
        if legacy.is_empty() {
            // The native Markdown bundle can register its own (non-Go) sources.
            assert!(
                !installed
                    .iter()
                    .any(|source| Arc::ptr_eq(source, local_completion_source()))
            );
            installed.clear();
        }
        assert_eq!(
            installed.len(),
            legacy.len(),
            "{name} at {at}: registration"
        );
        if let Some(local) = installed.get(1) {
            assert!(Arc::ptr_eq(local, local_completion_source()));
        }
        let result = |hit: CompletionSourceResult, fixed: bool| {
            assert_eq!(hit.to, None);
            let options = if fixed {
                assert!(!hit.options.is_empty());
                Value::Null
            } else {
                json!(
                    hit.options
                        .iter()
                        .map(|item| {
                            let kind = String::from_utf16(item.kind.as_deref().unwrap()).unwrap();
                            json!([item.label, kind])
                        })
                        .collect::<Vec<_>>()
                )
            };
            json!([hit.from, options])
        };
        for (mode, explicit) in [false, true].into_iter().enumerate() {
            let direct = local_completion_source()(state, at, explicit)
                .unwrap()
                .map(|hit| result(hit, false));
            assert_eq!(
                json!(direct),
                query["local"][mode],
                "{name} at {at}: standalone local, explicit={explicit}"
            );
            let found: Vec<_> = installed
                .iter()
                .zip(&legacy)
                .enumerate()
                .map(|(index, (source, legacy))| {
                    let fixed = index == 0;
                    let shared = source(state, at, explicit)
                        .unwrap()
                        .map(|hit| result(hit, fixed));
                    let legacy = legacy(state, at, explicit).map(|hit| {
                        let opts = if fixed {
                            Value::Null
                        } else {
                            json!(
                                hit.options
                                    .iter()
                                    .map(|item| json!([item.label, item.kind]))
                                    .collect::<Vec<_>>()
                            )
                        };
                        json!([hit.from, opts])
                    });
                    assert_eq!(
                        shared, legacy,
                        "{name} at {at}: source {index}, explicit={explicit}"
                    );
                    shared
                })
                .collect();
            assert_eq!(
                json!(found),
                query["installed"][mode],
                "{name} at {at}: installed sources, explicit={explicit}"
            );
        }
    }
}

#[test]
fn completion_uses_exact_mounted_ranges_and_the_left_syntax_path() {
    for row in include_str!("fixtures/go_mounted_utf16_completion.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let go = go_language().configure(Some(true), Some("strict Go"));
        let extension = match name {
            "bare Go" => go.utf16_extension(),
            "standalone source in JSON" => {
                Extension::group([json_language().utf16_extension(), completion_support()])
            }
            "quoted Go without support" | "quoted Go with support" => {
                let markdown = markdown_utf16_with_code_languages(
                    MarkdownConfig::default(),
                    MarkdownUnitCodeConfig {
                        code_languages: Arc::new([(
                            "go".encode_utf16().collect(),
                            MarkdownUnitCodeParser::Go(go),
                        )]),
                        default_code_language: None,
                    },
                );
                if name == "quoted Go with support" {
                    Extension::group([markdown, completion_support()])
                } else {
                    markdown
                }
            }
            "Go front matter body" => Extension::group([
                YamlUnitFrontmatterLanguage::new(move |units| go.parse_utf16(units)).extension(),
                completion_support(),
            ]),
            _ => panic!("unexpected fixture: {name}"),
        };
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let lines: Vec<_> = lines.iter().map(Vec::as_slice).collect();
        let before = EditorState::new_with_extensions(
            TextInput::Text(&Text::from_lines(&lines).unwrap()),
            EditorSelection::single(0, 0),
            Extension::group([
                extension,
                StateConfig::default().with_line_separator(&[58, 58]).into(),
            ]),
        )
        .unwrap();
        replay(&before, &row["queries"], name);
        let (from, to, insert): (usize, usize, Vec<u16>) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let after = before
            .update_specs(
                &[ChangeSpec {
                    range: from..to,
                    insert: TextInput::Units(&insert),
                }],
                None,
            )
            .unwrap()
            .state;
        replay(&after, &row["after"], name);
        replay(&before, &row["queries"], name);
    }
}
