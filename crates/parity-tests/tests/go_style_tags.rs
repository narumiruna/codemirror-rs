use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Transaction,
    language::{
        BidiIsolateOptions, HighlightTag, LanguageData, TagModifier,
        lezer::{ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, style_tags},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_snapshot, markdown_with_parser,
        },
    },
    language_data::{NativeSyntax, attached_language_snapshot, go_language},
    view::{Viewport, bidi::Direction},
};
use serde_json::{Value, json};

fn tag(tag: &HighlightTag) -> String {
    let mut name = tag.name().to_owned();
    for (modifier, text) in [
        (TagModifier::Definition, ":definition"),
        (TagModifier::Function, ":function"),
    ] {
        if tag.modifiers().contains(&modifier) {
            name.push_str(text);
        }
    }
    name
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn go_style_rules_and_configured_paint_match_pinned_grammar_rows() {
    for line in include_str!("fixtures/go_style_tags.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let stock = go_language();
        let data = LanguageFacet::new(Some(LanguageData::default().with("probe", "configured")));
        let configured = stock.with_node_props(&[
            LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(data.clone()))),
            ISOLATE.add(|row| match row.name() {
                "LineComment" => Some(None),
                "String" => Some(Some(Isolation::Rtl)),
                "FunctionDecl" => Some(Some(Isolation::Auto)),
                "DefName" => Some(Some(Isolation::Ltr)),
                _ => None,
            }),
            style_tags([
                ("FunctionDecl/...", vec![HighlightTag::new("meta")]),
                ("FunctionDecl/DefName", vec![HighlightTag::new("tagName")]),
                ("String!", vec![HighlightTag::new("keyword")]),
                ("LineComment", vec![]),
            ])
            .unwrap(),
        ]);
        let language = if mode == "stock" { stock } else { &configured };
        let source = row["source"].as_str().unwrap();
        let ext = if mode == "markdown" {
            let go = language.clone();
            markdown_with_parser(
                MarkdownConfig::default(),
                MarkdownParserConfig {
                    code_languages: Some(MarkdownCodeLanguages::Configured {
                        resolve: Arc::new(move |label| {
                            (label == "go-styles").then(|| MarkdownCodeParser::Go(go.clone()))
                        }),
                        fallback: None,
                    }),
                    ..MarkdownParserConfig::default()
                },
            )
        } else {
            check_raw_rules(language, source, &row);
            language.extension()
        };
        let mut state = EditorState::with_extensions(source, ext).unwrap();
        let inspect = |state: &EditorState, expected: &str| {
            let doc = attached_language_snapshot(state)
                .or_else(|| markdown_snapshot(state))
                .unwrap();
            check_spans(&doc, &row[expected], mode, expected);
            if let NativeSyntax::Go(syntax) = doc.syntax() {
                let options = BidiIsolateOptions {
                    always_isolate: true,
                    ..Default::default()
                };
                let viewport =
                    Viewport::around(state.text(), std::iter::once(0..state.text().len())).unwrap();
                let marks = syntax.bidi_isolate_marks(&viewport, options).unwrap();
                let ranges: Vec<_> = marks
                    .iter(0)
                    .map(|mark| {
                        let direction = match mark.value.bidi_direction() {
                            Some(Direction::Ltr) => "ltr",
                            Some(Direction::Rtl) => "rtl",
                            None => "auto",
                        };
                        (mark.from, mark.to, direction)
                    })
                    .collect();
                assert_eq!(
                    json!(ranges),
                    row["marks"][usize::from(expected == "post")],
                    "{mode} {expected}"
                );
            }
            let at = number(&row["probeAt"]);
            assert_eq!(
                json!(state.language_data_at::<&str>("probe", at, Assoc::After)),
                row["data"],
                "{mode}"
            );
            assert_eq!(
                json!(stock.is_active_at(state, at, Assoc::After)),
                row["active"],
                "{mode}"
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

fn check_raw_rules(language: &codemirror_rs::language_data::GoLanguage, source: &str, row: &Value) {
    let tree = language.parse(source).unwrap();
    let mut rules = Vec::new();
    let mut stack = vec![(tree.root(), Vec::new())];
    while let Some((node, mut parents)) = stack.pop() {
        if let Some(rule) = node.style_tags(&parents) {
            let range = node.range();
            rules.push(json!([
                node.term(),
                range.start,
                range.end,
                rule.tags.iter().map(tag).collect::<Vec<_>>(),
                rule.opaque,
                rule.inherit
            ]));
        }
        parents.push(node.name());
        stack.extend(node.children().rev().map(|child| (child, parents.clone())));
    }
    assert_eq!(json!(rules), row["rules"], "{}", row["mode"]);
}

fn check_spans(
    doc: &codemirror_rs::language_data::SupportedDocument,
    expected: &Value,
    mode: &str,
    label: &str,
) {
    let mut spans: Vec<(usize, usize, String)> = Vec::new();
    for span in doc.highlights(0..doc.text().len()).unwrap() {
        let label = span.tags.iter().map(tag).collect::<Vec<_>>().join(" ");
        if let Some(last) = spans.last_mut()
            && last.1 == span.range.start
            && last.2 == label
        {
            last.1 = span.range.end;
        } else {
            spans.push((span.range.start, span.range.end, label));
        }
    }
    assert_eq!(json!(spans), *expected, "{mode} {label}");
}
