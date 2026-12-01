use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, Transaction,
    commands::CommentTokens,
    language::{
        LanguageData,
        markdown::{
            MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig, markdown_snapshot,
            markdown_with_parser, plan_markdown_refresh,
        },
    },
    language_data::{
        CatalogLanguageExt, GoCompletionSource, LANGUAGES, LanguageDescription,
        deferred_catalog_code_languages, go_language, rust_language,
    },
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn check_snapshot(state: &EditorState, expected: &Value) {
    let step = expected["step"].as_str().unwrap();
    let ranges = |ranges: Vec<std::ops::Range<usize>>| {
        json!(ranges.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>())
    };
    let go = go_language();
    assert_eq!(ranges(go.find_regions(state)), expected["go"], "{step}");
    assert_eq!(
        ranges(rust_language().find_regions(state)),
        expected["rust"],
        "{step}"
    );

    for probe in expected["probes"].as_array().unwrap() {
        let at = byte(&probe[0]);
        for (side, index) in [(Assoc::Before, 1), (Assoc::After, 2)] {
            let data = state.language_data_at::<&str>("fenceProbe", at, side);
            let comments = state.language_data_at::<CommentTokens>("commentTokens", at, side);
            let comments: Vec<_> = comments.iter().map(|c| json!([c.line, c.block])).collect();
            // Go and Markdown sources share the same function pointer type.
            let autocomplete = state
                .language_data_at::<GoCompletionSource>("autocomplete", at, side)
                .len();
            assert_eq!(
                json!([
                    go.is_active_at(state, at, side),
                    data,
                    comments,
                    autocomplete
                ]),
                probe[index],
                "{step}, byte {at}, {side:?}",
            );
        }
    }
}

#[test]
fn deferred_go_fences_publish_stock_regions_and_read_go_facet_without_installing_support() {
    let rows: Vec<Value> = include_str!("fixtures/language_data_catalog_go_fences.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    let [setup, pending, published, edited] = rows.as_slice() else {
        panic!("expected four fixture rows");
    };
    let source = setup["source"].as_str().unwrap();
    let description = LanguageDescription::match_filename(LANGUAGES, "main.go").unwrap();
    assert_eq!(description.name, "Go");
    let load = description.catalog_support_load().unwrap();
    assert!(load.pending_load().is_none());
    assert!(load.support().is_none());
    let extension = Extension::group([
        markdown_with_parser(
            MarkdownConfig::default(),
            MarkdownParserConfig {
                code_languages: Some(deferred_catalog_code_languages(Some(
                    MarkdownCodeParser::Rust(rust_language().clone()),
                ))),
                ..Default::default()
            },
        ),
        go_language().data(LanguageData::default().with("fenceProbe", "go-only")),
    ]);
    let cold = EditorState::with_extensions(source, extension.clone()).unwrap();
    let original = markdown_snapshot(&cold).unwrap();
    check_snapshot(&cold, pending);
    assert!(plan_markdown_refresh(&cold).unwrap().is_none());

    let mut attempt = load.pending_load().unwrap();
    assert!(attempt.same_attempt(&load.load()));
    let Poll::Ready(Ok(support)) =
        Pin::new(&mut attempt).poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("Go loader did not settle");
    };
    assert!(std::ptr::eq(support.go_language().unwrap(), go_language()));
    assert!(Arc::ptr_eq(&support, &load.support().unwrap()));
    check_snapshot(&cold, pending);
    assert!(Arc::ptr_eq(&original, &markdown_snapshot(&cold).unwrap()));

    let mut state = cold.clone();
    state
        .update(plan_markdown_refresh(&cold).unwrap().unwrap())
        .unwrap();
    assert!(plan_markdown_refresh(&state).unwrap().is_none());
    assert_eq!(state.text(), cold.text());
    assert_eq!(state.selection(), cold.selection());
    check_snapshot(&state, published);
    check_snapshot(&cold, pending);
    let retained = state.clone();

    let change = &setup["change"];
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(
                byte(&change[0])..byte(&change[1]),
                change[2].as_str().unwrap(),
            ))
            .unwrap(),
        ))
        .unwrap();
    check_snapshot(&state, edited);
    check_snapshot(&retained, published);
    let recreated = EditorState::with_extensions(state.text().as_str(), extension).unwrap();
    check_snapshot(&recreated, edited);
    assert!(load.pending_load().is_none());
}
