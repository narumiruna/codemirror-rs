use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle,
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        get_indentation,
        lezer::{
            BRACKET_MATCHING_HANDLE, CLOSED_BY, FOLD, INDENT, LrBracketHandle, LrFoldCallback,
            LrIndentStrategy,
        },
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_with_parser,
        },
    },
    language_data::go_language,
    view::EditorView,
};
use serde_json::{Value, json};

fn extension(mode: &str, viewport: bool) -> Extension {
    let install = |language: &codemirror_rs::language_data::GoLanguage| {
        if viewport {
            language.viewport_extension()
        } else {
            language.extension()
        }
    };
    let language = go_language();
    let syntax = match mode {
        "stock" => install(language),
        "remove" => install(&language.with_node_props(&[
            INDENT.add(|row| (row.is("Block") || row.is("BlockComment")).then_some(None)),
            FOLD.add(|row| row.is("Block").then_some(None)),
        ])),
        "custom" | "markdown" => {
            let condition: LrIndentStrategy = Arc::new(|cx| {
                let at = cx.node().range().start;
                assert_eq!(cx.state()?.text().slice(at..at + 2), Some("if"));
                Some(cx.continue_indent().unwrap_or(0) + 3)
            });
            let block: LrIndentStrategy = Arc::new(|cx| Some(cx.base_indent()? + 7));
            let fold: LrFoldCallback = Arc::new(|node, state| {
                let first = node.children().next()?.range();
                assert_eq!(state.text().slice(first.clone()), Some("{"));
                Some(first.start..node.children().next_back()?.range().start)
            });
            let parent: LrBracketHandle = Arc::new(|node| node.parent());
            let language = language.with_node_props(&[
                INDENT.add(move |row| match row.name() {
                    "Block" => Some(Some(block.clone())),
                    "IfStatement" => Some(Some(condition.clone())),
                    _ => None,
                }),
                FOLD.add(move |row| row.is("Block").then(|| Some(fold.clone()))),
                CLOSED_BY.add(|row| row.is("[").then(|| vec!["}".into()])),
                BRACKET_MATCHING_HANDLE.add(move |row| row.is(")").then(|| Some(parent.clone()))),
            ]);
            if mode == "custom" {
                install(&language)
            } else {
                let parser = MarkdownCodeParser::Go(language);
                markdown_with_parser(
                    MarkdownConfig::default(),
                    MarkdownParserConfig {
                        code_languages: Some(MarkdownCodeLanguages::Configured {
                            resolve: Arc::new(move |name| {
                                (name == "go-conf").then(|| parser.clone())
                            }),
                            fallback: None,
                        }),
                        ..Default::default()
                    },
                )
            }
        }
        _ => panic!("unknown mode {mode}"),
    };
    Extension::group([
        syntax,
        bracket_matching(BracketMatchingOptions::default()),
        INDENT_UNIT.of(IndentStyle::parse("  ").unwrap()),
    ])
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn inspect(state: &EditorState, rows: &Value, mode: &str) {
    let split_crlf = state.text().as_str().find("\r\n").unwrap() + 1;
    assert_eq!(
        get_indentation(state, split_crlf, IndentOptions::default(), None).unwrap(),
        None,
        "{mode}: a syntax callback must not query the middle of CRLF"
    );
    for row in rows["indent"].as_array().unwrap() {
        let at = number(&row[0]);
        let sim = row[1].as_bool().unwrap();
        let options = IndentOptions {
            simulate_break: sim.then_some(at),
            simulate_double_break: sim,
            ..Default::default()
        };
        assert_eq!(
            json!(get_indentation(state, at, options, None).unwrap()),
            row[2],
            "{mode} indent {at} simulated={sim}"
        );
    }
    for row in rows["folds"].as_array().unwrap() {
        let fold = foldable_in_state(state, number(&row[0]), number(&row[1]));
        assert_eq!(
            json!(fold.map(|r| [r.start, r.end])),
            row[2],
            "{mode} fold {row}"
        );
    }
    let mut probes = state.clone();
    for row in rows["brackets"].as_array().unwrap() {
        let at = number(&row[0]);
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
        assert_eq!(json!(first), row[1], "{mode} bracket {at}");
    }
}

#[test]
fn go_indent_and_fold_rows_match_the_pin() {
    let fixture: Value = serde_json::from_str(
        include_str!("fixtures/go_editor_services.jsonl")
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let types = go_language().node_types();
    let pair = |row: &codemirror_rs::language::lezer::NodeType| json!([row.term(), row.name()]);
    let indent = types
        .filter(|row| row.prop(&INDENT).is_some())
        .map(pair)
        .collect::<Vec<_>>();
    let fold = go_language()
        .node_types()
        .filter(|row| row.prop(&FOLD).is_some())
        .map(pair)
        .collect::<Vec<_>>();
    assert_eq!(json!(indent), fixture["indent"]);
    assert_eq!(json!(fold), fixture["fold"]);
}

#[test]
fn published_go_services_use_the_same_configured_grammar_rows() {
    for line in include_str!("fixtures/go_editor_services.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        if mode == "markdown" {
            continue;
        }
        let state =
            EditorState::with_extensions(row["source"].as_str().unwrap(), extension(mode, true))
                .unwrap();
        let mut view = EditorView::<()>::new(state);
        let saved = view.state().clone();
        inspect(&saved, &row["before"], mode);
        let edit = &row["edit"];
        let changes = ChangeSet::single(Change::new(
            number(&edit[0])..number(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        view.update(Transaction::new(changes), (), |_| (None, ()))
            .unwrap();
        assert_eq!(view.state().text().as_str(), row["after"]);
        inspect(view.state(), &row["next"], mode);
        inspect(&saved, &row["before"], mode);
    }
}

#[test]
fn go_editor_services_use_configured_grammar_rows_in_original_bytes() {
    for line in include_str!("fixtures/go_editor_services.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let mut state =
            EditorState::with_extensions(row["source"].as_str().unwrap(), extension(mode, false))
                .unwrap();
        inspect(&state, &row["before"], mode);
        let saved = state.clone();
        let edit = &row["edit"];
        let changes = ChangeSet::single(Change::new(
            number(&edit[0])..number(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        state.update(Transaction::new(changes)).unwrap();
        assert_eq!(state.text().as_str(), row["after"].as_str().unwrap());
        inspect(&state, &row["next"], mode);
        inspect(&saved, &row["before"], mode);
    }
}
