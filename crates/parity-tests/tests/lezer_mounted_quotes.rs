use std::sync::Arc;

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Change, ChangeSet, EditorSelection, EditorState, Extension,
    LINE_SEPARATOR, Text, Transaction,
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
        let parser = if mode == "markdown-strict" {
            lezer_language().configure(Some(true), Some("body"))
        } else {
            lezer_language().clone()
        };
        MarkdownCodeLanguages::Configured {
            resolve: Arc::new(move |name| {
                (name == "lezer").then(|| MarkdownCodeParser::Lezer(parser.clone()))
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
            if mode == "markdown-strict" && !configured {
                continue;
            }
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
            let label = format!(
                "{mode}, {} {} configured={configured}",
                row["name"], row["separator"]
            );
            assert_insertion(&state, &row, &label);
            if let Some(expected) = row.get("edited") {
                let at = source.find("R {").unwrap();
                let rename = ChangeSet::single(Change::new(at..at + 1, "Rule")).unwrap();
                let mut edited = state.clone();
                edited.update(Transaction::new(rename)).unwrap();
                assert_insertion(&edited, expected, &label);
                assert_insertion(&state, &row, &label);
            }
        }
    }
}

fn assert_insertion(state: &EditorState, expected: &Value, label: &str) {
    let heads = |state: &EditorState| {
        state
            .selection()
            .ranges()
            .iter()
            .map(|range| range.head())
            .collect::<Vec<_>>()
    };
    assert_eq!(json!(state.text().as_str()), expected["source"], "{label}");
    assert_eq!(json!(heads(state)), expected["heads"], "{label}");
    let mut edited = state.clone();
    let result = insert_bracket(state, "\"").unwrap().map(|transaction| {
        edited.update(transaction).unwrap();
        edited.text().as_str()
    });
    assert_eq!(json!(result), expected["next"], "{label}");
    if result.is_some() {
        assert_eq!(json!(heads(&edited)), expected["afterHeads"], "{label}");
    }
}

#[test]
fn lezer_quotes_use_markdown_mounts_in_original_bytes() {
    replay("markdown");
    replay("markdown-strict");
}

#[test]
fn lezer_quotes_use_frontmatter_body_syntax_not_the_header() {
    replay("frontmatter");
}
