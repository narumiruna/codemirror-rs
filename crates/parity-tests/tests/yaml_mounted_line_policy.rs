use std::sync::Arc;

use codemirror_rs::{
    Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        HighlightTag,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_snapshot,
            markdown_with_parser,
        },
    },
    language_data::{LANGUAGES, yaml_language},
};
use serde_json::{Value, json};

fn check(state: &EditorState, row: &Value) {
    let snapshot = markdown_snapshot(state).unwrap();
    let comment = HighlightTag::new("lineComment");
    let highlights: Vec<_> = snapshot
        .highlights(0..state.text().len())
        .unwrap()
        .into_iter()
        .filter(|span| span.tags.contains(&comment))
        .map(|span| [span.range.start, span.range.end])
        .collect();
    assert_eq!(
        json!(highlights),
        row["comments"],
        "{} {:?}",
        row["mode"],
        row["separator"]
    );
    let regions: Vec<_> = yaml_language()
        .find_regions(state)
        .into_iter()
        .map(|range| [range.start, range.end])
        .collect();
    assert_eq!(
        json!(regions),
        row["regions"],
        "{} {:?}",
        row["mode"],
        row["separator"]
    );
}

#[test]
fn markdown_yaml_fences_keep_lone_cr_in_comments_with_explicit_lf() {
    let rows: Vec<Value> = include_str!("fixtures/yaml_mounted_line_policy.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let (pairs, rest) = rows.as_chunks::<2>();
    assert!(rest.is_empty());
    for [default, explicit] in pairs {
        let mode = default["mode"].as_str().unwrap();
        let source = default["source"].as_str().unwrap();
        let child =
            MarkdownCodeParser::Yaml(yaml_language().configure(Some(true), Some("strict YAML")));
        let code_languages = match mode {
            "stock" => MarkdownCodeLanguages::Catalog(LANGUAGES.into()),
            "fallback" => MarkdownCodeLanguages::Configured {
                resolve: Arc::new(|_| None),
                fallback: Some(child),
            },
            "configured" => MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |name| (name == "strict-yaml").then(|| child.clone())),
                fallback: None,
            },
            _ => unreachable!(),
        };
        let markdown = markdown_with_parser(
            Default::default(),
            MarkdownParserConfig {
                code_languages: Some(code_languages),
                ..Default::default()
            },
        );
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([markdown, slot.of(Extension::default())]),
        )
        .unwrap();
        check(&state, default);
        let retained = state.clone();
        state
            .update(
                Transaction::default()
                    .with_effects([slot.reconfigure(LINE_SEPARATOR.of("\n".to_owned()))]),
            )
            .unwrap();
        assert_eq!(state.text().as_str(), source);
        check(&state, explicit);
        check(&retained, default);
    }
}
