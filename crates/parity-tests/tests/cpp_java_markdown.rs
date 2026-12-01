use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorSelection, EditorState, Extension, Transaction,
    language::{
        HighlightTag, LanguageData,
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        java::JavaTop,
        lezer::{
            BRACKET_MATCHING_HANDLE, CLOSED_BY, FOLD, LANGUAGE_DATA, LanguageFacet,
            LrBracketHandle, LrFoldCallback, style_tags,
        },
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_snapshot, markdown_with_parser,
        },
    },
    language_data::{attached_language_snapshot, cpp_language, java_language},
};
use serde_json::{Value, json};

fn parser(mode: &str) -> MarkdownCodeParser {
    let program = LanguageFacet::new(Some(LanguageData::default().with("probe", "program")));
    let members = LanguageFacet::new(Some(LanguageData::default().with("probe", "members")));
    let data = LANGUAGE_DATA.add(move |row| {
        row.is_top().then(|| {
            Some(if row.is("ClassContent") {
                members.clone()
            } else {
                program.clone()
            })
        })
    });
    let fold: LrFoldCallback = Arc::new(|node, state| {
        let first = node.children().next()?.range();
        assert_eq!(state.text().slice(first.clone()), Some("{"));
        Some(first.start..node.children().next_back()?.range().start)
    });
    let is_cpp = mode == "cpp";
    let block = if is_cpp { "CompoundStatement" } else { "Block" };
    let parent: LrBracketHandle = Arc::new(|node| node.parent());
    let rules = [
        data,
        FOLD.add(move |row| row.is(block).then(|| Some(fold.clone()))),
        CLOSED_BY.add(|row| row.is("[").then(|| vec!["}".into()])),
        BRACKET_MATCHING_HANDLE.add(move |row| row.is("}").then(|| Some(parent.clone()))),
        style_tags([(
            if is_cpp { "RawString" } else { "StringLiteral" },
            vec![HighlightTag::new("atom")],
        )])
        .unwrap(),
    ];
    if is_cpp {
        MarkdownCodeParser::Cpp(cpp_language().with_node_props(&rules))
    } else {
        MarkdownCodeParser::Java(
            java_language()
                .configure(Some(JavaTop::ClassContent), None, None)
                .with_node_props(&rules),
        )
    }
}

fn extension(mode: &str) -> Extension {
    let child = parser(mode);
    if mode == "java-direct"
        && let MarkdownCodeParser::Java(ref java) = child
    {
        return Extension::group([
            java.extension(),
            bracket_matching(BracketMatchingOptions::default()),
        ]);
    }
    let named = mode == "cpp";
    let code = child.clone();
    let markdown = markdown_with_parser(
        MarkdownConfig::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |label| {
                    (named && label == "cpp-config").then(|| code.clone())
                }),
                fallback: (!named).then_some(child),
            }),
            ..Default::default()
        },
    );
    Extension::group([
        markdown,
        bracket_matching(BracketMatchingOptions::default()),
    ])
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn inspect(state: &EditorState, expected: &Value, mode: &str) {
    let at = number(&expected["probe"]);
    let snapshot = attached_language_snapshot(state)
        .or_else(|| markdown_snapshot(state))
        .unwrap();
    let span = at..at + 1;
    assert!(snapshot.highlight_context(&span).is_some());
    assert_eq!(
        json!(state.language_data_at::<&str>("probe", at, Assoc::After)),
        expected["data"]
    );
    let paint: Vec<_> = snapshot
        .highlights(0..state.text().len())
        .unwrap()
        .into_iter()
        .filter(|span| span.tags.contains(&HighlightTag::new("atom")))
        .map(|span| [span.range.start, span.range.end])
        .collect();
    assert_eq!(json!(paint), expected["paint"], "{mode}");
    for fold in expected["folds"].as_array().unwrap() {
        let range = foldable_in_state(state, number(&fold[0]), number(&fold[1]));
        assert_eq!(
            json!(range.map(|range| [range.start, range.end])),
            fold[2],
            "{mode} {fold}"
        );
    }
    let mut probes = state.clone();
    for bracket in expected["brackets"].as_array().unwrap() {
        let at = number(&bracket[0]);
        probes
            .update(Transaction::default().with_selection(EditorSelection::single(at, at)))
            .unwrap();
        let matches = state_bracket_matches(&probes).unwrap();
        let first = matches.first().map(|hit| {
            json!([
                [hit.start.start, hit.start.end],
                hit.end.clone().map(|r| [r.start, r.end]),
                hit.matched
            ])
        });
        assert_eq!(json!(first), bracket[1], "{mode} {at}");
    }
}

#[test]
fn configured_cpp_and_java_markdown_mounts_match_pinned_scoped_services() {
    for line in include_str!("fixtures/cpp_java_markdown.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let mut state =
            EditorState::with_extensions(row["source"].as_str().unwrap(), extension(mode)).unwrap();
        inspect(&state, &row["before"], mode);
        let old = state.clone();
        let edit = &row["edit"];
        let changes = ChangeSet::single(Change::new(
            number(&edit[0])..number(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        state.update(Transaction::new(changes)).unwrap();
        assert_eq!(state.text().as_str(), row["after"].as_str().unwrap());
        inspect(&state, &row["next"], mode);
        inspect(&old, &row["before"], mode);
    }
}
