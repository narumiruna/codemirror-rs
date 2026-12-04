use std::{ptr, sync::Arc};

use codemirror_rs::{
    Assoc, Compartment, EditorState, Extension, LanguageData, Transaction,
    commands::CommentTokens,
    language::markdown::{
        MarkdownCodeLanguages, MarkdownCodeSelection, MarkdownConfig, MarkdownParserConfig,
        markdown_snapshot, markdown_with_parser, plan_markdown_refresh,
    },
    language_data::{
        CatalogLanguageExt, CloseBracketData, LANGUAGES, LanguageDescription,
        ScriptCompletionSource, catalog_code_selection,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

#[test]
fn catalog_template_fences_route_the_loaded_root_and_embedded_facets() {
    let bundle = |name| {
        LANGUAGES
            .iter()
            .find(|entry| entry.name == name)
            .unwrap()
            .catalog_support_load()
            .unwrap()
            .load()
            .now_or_never()
            .unwrap()
            .unwrap()
    };
    for name in ["Vue", "Jinja", "Liquid"] {
        bundle(name);
    }
    let markers = Extension::group(
        ["Jinja", "Liquid", "HTML", "CSS", "JavaScript"].map(|name| {
            bundle(name)
                .catalog_data_facet()
                .unwrap()
                .of(LanguageData::default().with("templateFence", name))
        }),
    );
    let angular = LANGUAGES
        .iter()
        .find(|entry| entry.name == "Angular Template")
        .unwrap();
    let borrowed = angular.catalog_support_load().unwrap();
    let MarkdownCodeSelection::Load(owned) = catalog_code_selection(angular).unwrap() else {
        panic!("expected shared catalog load");
    };
    assert!(ptr::eq(owned.as_ref(), borrowed));
    assert!(borrowed.pending_load().is_none());
    assert!(borrowed.support().is_none());
    assert!(LanguageDescription::match_name(LANGUAGES, "ng", true).is_none());
    assert!(catalog_code_selection(&angular.clone()).is_none());
    let host = markdown_with_parser(
        MarkdownConfig {
            complete_html_tags: false,
            ..Default::default()
        },
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Deferred {
                resolve: Arc::new(move |info| {
                    if info == "ng" {
                        catalog_code_selection(angular)
                    } else {
                        LanguageDescription::match_name(LANGUAGES, info, true)
                            .and_then(catalog_code_selection)
                    }
                }),
                fallback: None,
            }),
            ..Default::default()
        },
    );
    let mut differences = Vec::new();
    for line in include_str!("fixtures/markdown_catalog_template_data.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["source"].as_str().unwrap();
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([host.clone(), slot.of(Extension::default())]),
        )
        .unwrap();
        if row["name"] == "ng" {
            let cold = state.clone();
            let waiting = borrowed.pending_load().unwrap();
            assert!(waiting.same_attempt(&owned.load()));
            assert!(waiting.now_or_never().unwrap().is_ok());
            let stage = plan_markdown_refresh(&state).unwrap().unwrap();
            state.update(stage).unwrap();
            assert!(plan_markdown_refresh(&state).unwrap().is_none());
            assert!(!Arc::ptr_eq(
                &markdown_snapshot(&cold).unwrap(),
                &markdown_snapshot(&state).unwrap()
            ));
        }
        let original = markdown_snapshot(&state).unwrap();
        state
            .update(Transaction::default().with_effects([slot.reconfigure(markers.clone())]))
            .unwrap();
        assert!(Arc::ptr_eq(&original, &markdown_snapshot(&state).unwrap()));
        for probe in row["probes"].as_array().unwrap() {
            let at = probe[0].as_u64().unwrap() as usize;
            for (side, want) in [(Assoc::Before, &probe[1]), (Assoc::After, &probe[2])] {
                let markers = state.language_data_at::<&str>("templateFence", at, side);
                let comments: Vec<_> = state
                    .language_data_at::<CommentTokens>("commentTokens", at, side)
                    .into_iter()
                    .map(|tokens| (tokens.line, tokens.block))
                    .collect();
                let brackets: Vec<_> = state
                    .language_data_at::<CloseBracketData>("closeBrackets", at, side)
                    .into_iter()
                    .map(|value| value.brackets)
                    .collect();
                let completions = state
                    .language_data_at::<ScriptCompletionSource>("autocomplete", at, side)
                    .len();
                let actual = json!([markers, comments, brackets, completions]);
                if actual != *want {
                    differences.push(format!(
                        "{} at {at} {side:?}: {actual} != {want}",
                        row["name"]
                    ));
                }
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
