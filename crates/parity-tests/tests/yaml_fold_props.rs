use std::sync::Arc;

use codemirror_rs::view::EditorView;
use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Transaction,
    language::{
        fold::foldable_in_state,
        lezer::{FOLD, LrFoldCallback},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_with_parser,
        },
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{YamlLanguage, yaml_language},
};
use serde_json::{Value, json};

fn yaml_configured(mode: &str) -> YamlLanguage {
    let flow: LrFoldCallback = Arc::new(|node, state| {
        let first = node.children().next()?.range();
        assert_eq!(state.text().slice(first.clone()), Some("["));
        assert_eq!(node.parent()?.name(), "Pair");
        Some(first.start..node.children().next_back()?.range().start)
    });
    match mode {
        "stock" => yaml_language().clone(),
        "remove" => yaml_language().with_node_props(&[FOLD.add(|row| {
            matches!(
                row.name(),
                "Pair" | "Item" | "FlowSequence" | "BlockLiteral"
            )
            .then_some(None)
        })]),
        _ => yaml_language().with_node_props(&[FOLD.add(move |row| match row.name() {
            "Pair" => Some(None),
            "FlowSequence" => Some(Some(flow.clone())),
            _ => None,
        })]),
    }
}

fn extension(mode: &str) -> Extension {
    let yaml = yaml_configured(mode);
    match mode {
        "frontmatter" => YamlFrontmatterLanguage::with_yaml(yaml)
            .state_field(Extension::default())
            .extension(),
        "markdown" => markdown_with_parser(
            MarkdownConfig::default(),
            MarkdownParserConfig {
                code_languages: Some(MarkdownCodeLanguages::Configured {
                    resolve: Arc::new(move |label| {
                        (label == "yaml-conf").then(|| MarkdownCodeParser::Yaml(yaml.clone()))
                    }),
                    fallback: None,
                }),
                ..MarkdownParserConfig::default()
            },
        ),
        _ => yaml.extension(),
    }
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn inspect(state: &EditorState, expected: &Value, label: &str) {
    for line in expected.as_array().unwrap() {
        let start = byte(&line[0]);
        let end = byte(&line[1]);
        let fold = foldable_in_state(state, start, end).map(|r| [r.start, r.end]);
        assert_eq!(json!(fold), line[2], "{label} {start}..{end}");
    }
}

#[test]
fn configured_yaml_folds_match_pinned_standalone_and_mounted_queries() {
    check_folds(false);
}

#[test]
fn published_yaml_folds_match_pinned_queries() {
    check_folds(true);
}

fn check_folds(published: bool) {
    for line in include_str!("fixtures/yaml_fold_props.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["kind"] == "rows" {
            let rows: Vec<_> = yaml_language()
                .node_types()
                .filter(|row| row.prop(&FOLD).is_some())
                .map(|row| json!([row.term(), row.name()]))
                .collect();
            assert_eq!(json!(rows), row["rows"]);
            continue;
        }
        let mode = row["mode"].as_str().unwrap();
        let extension = if published {
            if matches!(mode, "frontmatter" | "markdown") {
                continue;
            }
            yaml_configured(mode).viewport_extension()
        } else {
            extension(mode)
        };
        let state =
            EditorState::with_extensions(row["source"].as_str().unwrap(), extension).unwrap();
        let mut view = EditorView::<()>::new(state);
        inspect(view.state(), &row["beforeFolds"], mode);
        let old = view.state().clone();
        let edit = &row["edit"];
        let changes = ChangeSet::single(Change::new(
            byte(&edit[0])..byte(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        view.update(Transaction::new(changes), (), |_| (None, ()))
            .unwrap();
        let state = view.state();
        assert_eq!(
            state.text().as_str(),
            row["after"].as_str().unwrap(),
            "{mode}"
        );
        inspect(state, &row["afterFolds"], mode);
        inspect(&old, &row["beforeFolds"], mode);
    }
}
