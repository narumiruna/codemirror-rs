use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Transaction,
    language::{
        HighlightSpan, HighlightTag, TagModifier,
        lezer::style_tags,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_snapshot, markdown_with_parser,
        },
    },
    language_data::{RustLanguage, attached_language_snapshot, rust_language},
};
use serde_json::{Value, json};

fn tag(tag: &HighlightTag) -> String {
    let mut name = tag.name().to_owned();
    for (modifier, suffix) in [
        (TagModifier::Special, ":special"),
        (TagModifier::Definition, ":definition"),
        (TagModifier::Function, ":function"),
    ] {
        if tag.modifiers().contains(&modifier) {
            name.push_str(suffix);
        }
    }
    name
}

fn summarize<'a>(spans: impl IntoIterator<Item = HighlightSpan<'a>>) -> Value {
    let mut colors = Vec::<(usize, usize, String)>::new();
    for span in spans {
        let label = span.tags.iter().map(tag).collect::<Vec<_>>().join(" ");
        if let Some(last) = colors.last_mut()
            && last.1 == span.range.start
            && last.2 == label
        {
            last.1 = span.range.end;
        } else {
            colors.push((span.range.start, span.range.end, label));
        }
    }
    json!(colors)
}

fn configured() -> RustLanguage {
    rust_language().with_node_props(&[style_tags([
        ("Attribute/...", vec![HighlightTag::new("comment")]),
        (
            "FunctionItem/BoundIdentifier",
            vec![HighlightTag::new("tagName")],
        ),
        (
            "CallExpression/FieldExpression/FieldIdentifier",
            vec![HighlightTag::new("propertyName")],
        ),
        ("RawString!", vec![HighlightTag::new("keyword")]),
        ("LineComment", vec![]),
    ])
    .unwrap()])
}

fn extension(mode: &str, language: RustLanguage) -> Extension {
    if mode != "markdown" {
        return language.extension();
    }
    markdown_with_parser(
        MarkdownConfig::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |info| {
                    (info == "rust-config").then(|| MarkdownCodeParser::Rust(language.clone()))
                }),
                fallback: None,
            }),
            ..MarkdownParserConfig::default()
        },
    )
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn rust_style_rules_and_configured_paint_match_pinned_trees() {
    for line in include_str!("fixtures/rust_style_tags.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let language = if mode == "stock" {
            rust_language().clone()
        } else {
            configured()
        };
        if mode != "markdown" {
            let tree = language.parse(source).unwrap();
            let mut pending = vec![(tree.root(), Vec::new())];
            let mut rules = Vec::new();
            while let Some((node, mut parents)) = pending.pop() {
                if let Some(rule) = node.style_tags(&parents) {
                    rules.push(json!([
                        node.term(),
                        node.range().start,
                        node.range().end,
                        rule.tags.iter().map(tag).collect::<Vec<_>>(),
                        rule.opaque,
                        rule.inherit
                    ]));
                }
                parents.push(node.name());
                pending.extend(node.children().rev().map(|node| (node, parents.clone())));
            }
            assert_eq!(json!(rules), row["raw"]["rules"], "{mode}");
        }
        let mut state = EditorState::with_extensions(source, extension(mode, language)).unwrap();
        let inspect = |state: &EditorState, expected: &str| {
            let doc = attached_language_snapshot(state)
                .or_else(|| markdown_snapshot(state))
                .unwrap();
            let range = 0..state.text().len();
            assert_eq!(
                summarize(doc.highlights(range).unwrap()),
                row[expected],
                "{mode} {expected}"
            );
        };
        inspect(&state, "pre");
        let retained = state.clone();
        let edit = &row["edit"];
        state
            .update(Transaction::new(
                ChangeSet::single(Change::new(
                    number(&edit[0])..number(&edit[1]),
                    edit[2].as_str().unwrap(),
                ))
                .unwrap(),
            ))
            .unwrap();
        assert_eq!(state.text().as_str(), row["after"].as_str().unwrap());
        inspect(&state, "post");
        inspect(&retained, "pre");
    }
}
