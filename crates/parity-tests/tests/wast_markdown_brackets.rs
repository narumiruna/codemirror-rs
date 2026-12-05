use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, Transaction,
    language::{
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_with_parser,
        },
        wast::{BRACKET_MATCHING_HANDLE, CLOSED_BY, OPENED_BY, WastBracketHandle},
    },
    language_data::wast_language,
};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/wast_markdown_brackets.jsonl")).unwrap()
}

#[test]
fn fixture_pins_match_the_manifest() {
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let mut pins = ["packages", "referenceDependencies", "runtimeDependencies"]
        .into_iter()
        .flat_map(|key| manifest[key].as_array().unwrap())
        .collect::<Vec<_>>();
    let row = fixture();
    for pin in row["packages"].as_array().unwrap() {
        let index = pins
            .iter()
            .position(|entry| entry["name"] == pin["name"])
            .unwrap();
        let expected = pins.swap_remove(index);
        for key in ["version", "tarball", "integrity", "commit"] {
            assert_eq!(pin[key], expected[key], "{}: {key}", pin["name"]);
        }
    }
}

fn mount(parser: MarkdownCodeParser) -> Extension {
    markdown_with_parser(
        MarkdownConfig {
            complete_html_tags: false,
            ..Default::default()
        },
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |info| (info == "wat").then(|| parser.clone())),
                fallback: None,
            }),
            ..Default::default()
        },
    )
}

fn select(at: usize) -> Transaction {
    Transaction::default().with_selection(EditorSelection::single(at, at))
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

#[test]
fn projected_wast_brackets_match_the_pinned_harness() {
    let row = fixture();
    let source = row["source"].as_str().unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let keyword: WastBracketHandle = Arc::new({
        let calls = calls.clone();
        move |node| {
            let keyword = node
                .children()
                .find(|child| child.node_type().is("Keyword"));
            calls.lock().unwrap().push(json!([
                span(node.range()),
                keyword.map(|child| span(child.range()))
            ]));
            keyword
        }
    });
    let stock = wast_language();
    let apps = stock.with_node_props(&[
        CLOSED_BY.add(|row| row.is("App").then(|| vec!["App".into()])),
        OPENED_BY.add(|row| row.is("App").then(|| vec!["App".into()])),
        BRACKET_MATCHING_HANDLE.add(move |row| row.is("App").then(|| Some(keyword.clone()))),
    ]);
    for query in row["queries"].as_array().unwrap() {
        let language = if query["configured"] == true {
            &apps
        } else {
            stock
        };
        let options = &query["options"];
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([
                mount(MarkdownCodeParser::Wast(language.clone())),
                bracket_matching(BracketMatchingOptions {
                    brackets: options["brackets"].as_str().map(Arc::from),
                    max_scan_distance: options["maxScanDistance"].as_u64().map(|n| n as usize),
                    ..Default::default()
                }),
            ]),
        )
        .unwrap();
        let head = query["head"].as_u64().unwrap() as usize;
        state.update(select(head)).unwrap();
        let hits = state_bracket_matches(&state).unwrap();
        assert!(hits.len() <= 1);
        let hit = hits.first().map(|hit| {
            json!([
                span(hit.start.clone()),
                hit.end.clone().map(span),
                hit.matched
            ])
        });
        assert_eq!(json!(hit), query["caret"], "{}", query["name"]);
        let actual = std::mem::take(&mut *calls.lock().unwrap());
        assert_eq!(json!(actual), query["calls"], "{}", query["name"]);
    }

    let mut state = EditorState::with_extensions(
        source,
        Extension::group([
            mount(MarkdownCodeParser::Wast(apps)),
            bracket_matching(BracketMatchingOptions::default()),
        ]),
    )
    .unwrap();
    let split_utf8 = source.rfind('😀').unwrap() + 1;
    assert!(state.update(select(split_utf8)).is_err());
    let split_crlf = source.find("[😀\r\n").unwrap() + "[😀\r".len();
    state.update(select(split_crlf)).unwrap();
    assert!(state_bracket_matches(&state).unwrap().is_empty());
    assert!(calls.lock().unwrap().is_empty());
}
