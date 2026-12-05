use std::sync::Arc;

use codemirror_rs::{
    Assoc, EditorState,
    language::markdown::{
        MarkdownCodeParser, MarkdownParserConfig, markdown_snapshot, markdown_with_parser,
        plan_markdown_refresh,
    },
    language_data::{
        CatalogLanguageExt, LANGUAGES, LanguageDescription, NativeLanguage,
        deferred_catalog_code_languages_for, wast_language,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

#[test]
fn deferred_fences_use_the_selected_stock_descriptions_in_caller_order() {
    let fixture: Value = serde_json::from_str(include_str!(
        "fixtures/language_data_catalog_selection.json"
    ))
    .unwrap();
    let source = fixture["source"].as_str().unwrap();
    let probes: Vec<usize> = serde_json::from_value(fixture["probes"].clone()).unwrap();
    let by_name = |name| LanguageDescription::match_name(LANGUAGES, name, false).unwrap();
    let js = LanguageDescription::match_filename(LANGUAGES, "script.mjs")
        .unwrap()
        .catalog_support_load()
        .unwrap();
    let java = by_name("Java").catalog_support_load().unwrap();
    let at_probes = |state: &EditorState| {
        let snapshot = markdown_snapshot(state).unwrap();
        json!(
            probes
                .iter()
                .map(|&pos| {
                    match snapshot.language_at(pos, Assoc::After) {
                        None | Some(NativeLanguage::Markdown) => None,
                        Some(NativeLanguage::Javascript(_)) => Some("JavaScript"),
                        Some(NativeLanguage::Java) => Some("Java"),
                        Some(NativeLanguage::Wast) => Some("WebAssembly"),
                        language => panic!("unexpected language at {pos}: {language:?}"),
                    }
                })
                .collect::<Vec<_>>()
        )
    };
    let pending = || {
        LANGUAGES
            .iter()
            .filter_map(CatalogLanguageExt::catalog_support_load)
            .filter(|load| load.pending_load().is_some())
            .map(|load| load.description().name)
            .collect::<Vec<_>>()
    };
    assert!(pending().is_empty());
    let mut cases = Vec::new();
    for expected in fixture["cases"].as_array().unwrap() {
        let descriptions = expected["order"]
            .as_array()
            .unwrap()
            .iter()
            .map(|name| by_name(name.as_str().unwrap()));
        let extension = markdown_with_parser(
            Default::default(),
            MarkdownParserConfig {
                code_languages: Some(deferred_catalog_code_languages_for(
                    descriptions,
                    Some(MarkdownCodeParser::Wast(wast_language().clone())),
                )),
                ..Default::default()
            },
        );
        let cold = EditorState::with_extensions(source, extension.clone()).unwrap();
        assert_eq!(json!(pending()), expected["pending"]);
        assert_eq!(at_probes(&cold), expected["before"]);
        assert!(plan_markdown_refresh(&cold).unwrap().is_none());
        cases.push((extension, cold, expected, js.pending_load().unwrap()));
    }
    let attempt = &cases[0].3;
    assert!(
        cases
            .iter()
            .all(|(_, _, _, other)| attempt.same_attempt(other))
    );
    assert!(js.load().same_attempt(attempt));
    assert!(js.support().is_none());
    assert!(java.support().is_none());
    for load in [js, java] {
        let pending = load.pending_load().unwrap();
        let waiter = load.load();
        assert!(waiter.same_attempt(&pending));
        let loaded = waiter.now_or_never().unwrap().unwrap();
        assert!(load.load().same_attempt(&pending));
        assert!(Arc::ptr_eq(&loaded, &load.support().unwrap()));
    }
    assert!(pending().is_empty());

    for (extension, cold, expected, _) in cases {
        assert_eq!(at_probes(&cold), expected["before"]);
        let mut published = cold.clone();
        published
            .update(plan_markdown_refresh(&cold).unwrap().unwrap())
            .unwrap();
        assert_eq!(published.text(), cold.text());
        assert_eq!(published.selection(), cold.selection());
        assert_eq!(at_probes(&published), expected["after"]);
        assert_eq!(at_probes(&cold), expected["before"]);
        assert!(plan_markdown_refresh(&published).unwrap().is_none());
        let warm = EditorState::with_extensions(source, extension).unwrap();
        assert_eq!(at_probes(&warm), expected["after"]);
    }
    let excluded = by_name("JSON").catalog_support_load().unwrap();
    assert!(excluded.support().is_none());
    assert!(pending().is_empty());
}
