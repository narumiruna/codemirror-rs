use std::sync::Arc;

use codemirror_rs::view::EditorView;
use codemirror_rs::{
    EditorSelection, EditorState, Extension, Transaction,
    language::{
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        lezer::{BRACKET_MATCHING_HANDLE, CLOSED_BY, LrBracketHandle},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_with_parser,
        },
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::yaml_language,
};
use serde_json::{Value, json};

fn extensions(mode: &str, after_cursor: bool, published: bool) -> Extension {
    let stock = yaml_language();
    let parent: LrBracketHandle = Arc::new(|node| node.parent());
    let configured = stock.with_node_props(&[
        CLOSED_BY.add(|row| row.is("[").then(|| vec!["}".into()])),
        BRACKET_MATCHING_HANDLE.add(move |row| row.is("}").then(|| Some(parent.clone()))),
    ]);
    let language = match mode {
        "stock" if published => stock.viewport_extension(),
        "stock" => stock.extension(),
        "frontmatter" => YamlFrontmatterLanguage::with_yaml(configured)
            .state_field(Extension::default())
            .extension(),
        "markdown" => markdown_with_parser(
            MarkdownConfig::default(),
            MarkdownParserConfig {
                code_languages: Some(MarkdownCodeLanguages::Configured {
                    resolve: Arc::new(move |label| {
                        (label == "y").then(|| MarkdownCodeParser::Yaml(configured.clone()))
                    }),
                    fallback: None,
                }),
                ..Default::default()
            },
        ),
        _ if published => configured.viewport_extension(),
        _ => configured.extension(),
    };
    Extension::group([
        language,
        bracket_matching(BracketMatchingOptions {
            after_cursor: Some(after_cursor),
            brackets: Some("()".into()),
            ..Default::default()
        }),
    ])
}

#[test]
fn yaml_bracket_roles_and_handles_match_the_pinned_editor() {
    check_brackets(false);
}

#[test]
fn published_yaml_brackets_match_pinned_queries() {
    check_brackets(true);
}

fn check_brackets(published: bool) {
    for line in include_str!("fixtures/yaml_bracket_props.jsonl").lines() {
        let row = serde_json::from_str::<Value>(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        if published && matches!(mode, "frontmatter" | "markdown") {
            continue;
        }
        let state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            extensions(mode, row["afterCursor"].as_bool().unwrap(), published),
        )
        .unwrap();
        let mut state = EditorView::<()>::new(state).state().clone();
        for check in row["checks"].as_array().unwrap() {
            let at = usize::try_from(check[0].as_u64().unwrap()).unwrap();
            state
                .update(Transaction::default().with_selection(EditorSelection::single(at, at)))
                .unwrap();
            let hits = state_bracket_matches(&state).unwrap();
            assert!(hits.len() <= 1);
            let hit = hits.first().map(|hit| {
                json!([
                    [hit.start.start, hit.start.end],
                    hit.end.clone().map(|r| [r.start, r.end]),
                    hit.matched
                ])
            });
            assert_eq!(json!(hit), check[1], "{mode} at {at}");
        }
    }
}
