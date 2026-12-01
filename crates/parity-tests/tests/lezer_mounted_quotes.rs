use std::sync::Arc;

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    autocomplete::brackets::{close_brackets, insert_bracket},
    language::{
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_with_parser,
        },
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{NativeLanguage, lezer_language},
};
use serde_json::{Value, json};

fn host(mode: &str, configured: bool) -> Extension {
    if mode == "frontmatter" {
        let wrapper = if configured {
            YamlFrontmatterLanguage::with_lezer(lezer_language().configure(None, Some("body")))
        } else {
            YamlFrontmatterLanguage::new(NativeLanguage::LezerGrammar)
        };
        return wrapper.state_field(Extension::default()).extension();
    }
    let code_languages = if configured {
        MarkdownCodeLanguages::Configured {
            resolve: Arc::new(|name| {
                (name == "lezer").then(|| MarkdownCodeParser::Lezer(lezer_language().clone()))
            }),
            fallback: None,
        }
    } else {
        MarkdownCodeLanguages::Resolve(Arc::new(|name| {
            (name == "lezer").then_some(NativeLanguage::LezerGrammar)
        }))
    };
    markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(code_languages),
            ..Default::default()
        },
    )
}

fn replay(mode: &str) {
    for row in include_str!("fixtures/lezer_mounted_quotes.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        if row["mode"] != mode {
            continue;
        }
        let source = row["source"].as_str().unwrap();
        let heads: Vec<usize> = serde_json::from_value(row["heads"].clone()).unwrap();
        let selection = EditorSelection::new(
            heads
                .into_iter()
                .map(|at| EditorSelection::cursor(at, None, None, None))
                .collect(),
            0,
        )
        .unwrap();
        let policy = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
        for configured in [false, true] {
            let state = EditorState::create_from_text(
                Text::new(source),
                Some(selection.clone()),
                Extension::group([
                    close_brackets(),
                    ALLOW_MULTIPLE_SELECTIONS.of(true),
                    host(mode, configured),
                    policy.clone(),
                ]),
            )
            .unwrap();
            let mut edited = state.clone();
            let result = insert_bracket(&state, "\"").unwrap().map(|transaction| {
                edited.update(transaction).unwrap();
                edited.text().as_str()
            });
            let label = format!(
                "{mode}, {} {} configured={configured}",
                row["name"], row["separator"]
            );
            assert_eq!(json!(result), row["next"], "{label}");
            if result.is_some() {
                let heads: Vec<_> = edited
                    .selection()
                    .ranges()
                    .iter()
                    .map(|range| range.head())
                    .collect();
                assert_eq!(json!(heads), row["afterHeads"], "{label}");
            }
            assert_eq!(state.selection(), &selection);
            assert_eq!(state.text().as_str(), source);
        }
    }
}

#[test]
fn lezer_quotes_use_contiguous_markdown_mounts_in_original_bytes() {
    replay("markdown");
}

#[test]
fn lezer_quotes_use_frontmatter_body_syntax_not_the_header() {
    replay("frontmatter");
}
