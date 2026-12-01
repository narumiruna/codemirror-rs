use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Change, ChangeSet, ConfigurationError, EditError, EditorState, Transaction,
    language::markdown::{
        MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig, markdown_snapshot,
        markdown_with_parser, plan_markdown_refresh,
    },
    language_data::{
        CatalogLanguageExt, LANGUAGES, LanguageDescription, SupportLoad,
        deferred_catalog_code_languages, json_language, wast_language,
    },
};
use serde_json::{Value, json};

fn regions(state: &EditorState) -> Value {
    json!(
        [
            json_language().find_regions(state),
            wast_language().find_regions(state)
        ]
        .map(|ranges| ranges
            .into_iter()
            .map(|r| [r.start, r.end])
            .collect::<Vec<_>>())
    )
}

fn stock_load(filename: &str) -> &SupportLoad {
    LanguageDescription::match_filename(LANGUAGES, filename)
        .unwrap()
        .catalog_support_load()
        .unwrap()
}

#[test]
fn catalog_markdown_requests_only_selected_descriptions_and_publishes_on_refresh() {
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/language_data_catalog_markdown.json")).unwrap();
    let source = expected["source"].as_str().unwrap();
    let handles: Vec<_> = LANGUAGES
        .iter()
        .filter_map(CatalogLanguageExt::catalog_support_load)
        .collect();
    let supported = || {
        handles
            .iter()
            .filter(|load| load.support().is_some())
            .map(|load| load.description().name)
            .collect::<Vec<_>>()
    };
    let pending = || {
        handles
            .iter()
            .filter(|load| load.pending_load().is_some())
            .map(|load| load.description().name)
            .collect::<Vec<_>>()
    };
    assert_eq!(json!(supported()), expected["cold"]);
    assert!(pending().is_empty());
    let extension = markdown_with_parser(
        MarkdownConfig::default(),
        MarkdownParserConfig {
            code_languages: Some(deferred_catalog_code_languages(Some(
                MarkdownCodeParser::Wast(wast_language().clone()),
            ))),
            ..Default::default()
        },
    );
    let state = EditorState::with_extensions(source, extension.clone()).unwrap();
    let original = markdown_snapshot(&state).unwrap();
    assert_eq!(json!(pending()), expected["pending"]);
    assert_eq!(json!(supported()), expected["initial"]["support"]);
    assert_eq!(regions(&state), expected["initial"]["regions"]);
    assert!(plan_markdown_refresh(&state).unwrap().is_none());

    let c = stock_load("source.c");
    let json = stock_load("data.json");
    let mut c_waiter = c.pending_load().unwrap();
    let mut json_waiter = json.pending_load().unwrap();
    assert_eq!(
        json!(json_waiter.same_attempt(&json.load())),
        expected["joined"]
    );
    let mut cx = Context::from_waker(Waker::noop());
    let Poll::Ready(Ok(c_support)) = Pin::new(&mut c_waiter).poll(&mut cx) else {
        panic!("C fence did not request its loader");
    };
    assert_eq!(pending(), ["JSON"]);
    assert!(
        plan_markdown_refresh(&state).unwrap().is_none(),
        "the empty fence has no body to publish"
    );
    let Poll::Ready(Ok(json_support)) = Pin::new(&mut json_waiter).poll(&mut cx) else {
        panic!("JSON fences did not request their loader");
    };
    assert!(pending().is_empty());
    let cached = Arc::ptr_eq(&c.support().unwrap(), &c_support)
        && Arc::ptr_eq(&json.support().unwrap(), &json_support)
        && json_waiter.same_attempt(&json.load());
    assert_eq!(
        json!({"support": supported(), "regions": regions(&state), "cached": cached}),
        expected["settled"]
    );
    assert!(Arc::ptr_eq(&original, &markdown_snapshot(&state).unwrap()));

    let plan = plan_markdown_refresh(&state).unwrap().unwrap();
    assert!(!plan.add_to_history());
    let mut edited = state.clone();
    edited
        .update(Transaction::new(
            ChangeSet::single(Change::new(2..2, "!")).unwrap(),
        ))
        .unwrap();
    let reject = Err(EditError::Configuration(
        ConfigurationError::InvalidFieldData,
    ));
    assert_eq!(edited.update(plan.clone()), reject);
    let mut published = state.clone();
    published.update(plan.clone()).unwrap();
    assert_eq!(published.update(plan), reject);
    assert_eq!(published.text(), state.text());
    assert_eq!(published.selection(), state.selection());
    assert_eq!(regions(&published), expected["published"]);
    assert!(plan_markdown_refresh(&published).unwrap().is_none());
    assert_eq!(regions(&state), expected["initial"]["regions"]);

    let recreated = EditorState::with_extensions(source, extension).unwrap();
    assert_eq!(regions(&recreated), expected["published"]);
    assert!(pending().is_empty());
}
