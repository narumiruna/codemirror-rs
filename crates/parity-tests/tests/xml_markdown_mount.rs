use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorSelection, EditorState, Extension, Transaction,
    language::{
        IndentOptions, LanguageData,
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        get_indentation,
        lezer::{
            BRACKET_MATCHING_HANDLE, FOLD, INDENT, LrBracketHandle, LrFoldCallback,
            LrIndentStrategy,
        },
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_with_parser,
        },
    },
    language_data::xml_language,
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn mount() -> Extension {
    let fold: LrFoldCallback = Arc::new(|node, _| {
        Some(
            node.children().next()?.range().end - 1..node.children().next_back()?.range().start + 1,
        )
    });
    let indent: LrIndentStrategy = Arc::new(|cx| {
        assert!(cx.state().is_some());
        Some(19)
    });
    let bracket: LrBracketHandle = Arc::new(|node| node.children().next());
    let configured = MarkdownCodeParser::Xml(
        xml_language()
            .with_node_props(&[
                FOLD.add(move |row| row.is("Element").then(|| Some(fold.clone()))),
                INDENT.add(move |row| row.is("Element").then(|| Some(indent.clone()))),
                BRACKET_MATCHING_HANDLE
                    .add(move |row| row.is("OpenTag").then(|| Some(bracket.clone()))),
            ])
            .configure(None, Some("xml-mounted")),
    );
    let resolved = configured.clone();
    let parser = MarkdownParserConfig {
        code_languages: Some(MarkdownCodeLanguages::Configured {
            resolve: Arc::new(move |label| (label == "mx").then(|| resolved.clone())),
            fallback: Some(configured),
        }),
        ..MarkdownParserConfig::default()
    };
    Extension::group([
        markdown_with_parser(MarkdownConfig::default(), parser),
        bracket_matching(BracketMatchingOptions::default()),
        xml_language().data(LanguageData::default().with("probe", "xml")),
    ])
}

fn inspect(state: &EditorState, row: &Value) {
    assert_eq!(state.text().as_str(), row["source"].as_str().unwrap());
    let xml = xml_language();
    let ranges: Vec<_> = xml
        .find_regions(state)
        .into_iter()
        .map(|r| [r.start, r.end])
        .collect();
    assert_eq!(json!(ranges), row["regions"]);
    for probe in row["queries"].as_array().unwrap() {
        let at = byte(&probe["at"]);
        let indentation = get_indentation(
            state,
            byte(&probe["indent"]),
            IndentOptions::default(),
            None,
        )
        .unwrap();
        assert_eq!(json!(indentation), probe["indentColumn"], "{probe}");
        assert_eq!(
            json!(state.language_data_at::<&str>("probe", at, Assoc::After)),
            probe["data"],
            "{probe}"
        );
        assert_eq!(
            json!(xml.is_active_at(state, at, Assoc::After)),
            probe["active"],
            "{probe}"
        );
        let fold = foldable_in_state(state, byte(&probe["line"][0]), byte(&probe["line"][1]))
            .map(|r| [r.start, r.end]);
        assert_eq!(json!(fold), probe["fold"], "{probe}");
        let mut selected = state.clone();
        selected
            .update(Transaction::default().with_selection(EditorSelection::single(at, at)))
            .unwrap();
        let hits = state_bracket_matches(&selected).unwrap();
        assert!(hits.len() <= 1);
        let bracket = hits.first().map(|m| {
            json!([
                [m.start.start, m.start.end],
                m.end.clone().map(|r| [r.start, r.end]),
                m.matched
            ])
        });
        assert_eq!(json!(bracket), probe["bracket"], "{probe}");
    }
}

#[test]
fn named_and_quoted_xml_mounts_keep_configured_services_after_edits() {
    let rows: Vec<Value> = include_str!("fixtures/xml_markdown_mount.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let [before, after] = rows.as_slice() else {
        unreachable!()
    };
    let source = before["source"].as_str().unwrap();
    let mut state = EditorState::with_extensions(source, mount()).unwrap();
    inspect(&state, before);
    let retained = state.clone();
    let at = source.find("id=\"😀").unwrap() + 4;
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(at..at + 4, "鳥")).unwrap(),
        ))
        .unwrap();
    inspect(&state, after);
    inspect(&retained, before);
}
