//! Replay the quoted CRLF fence from the verified CodeMirror 6.5.2 archives.

use std::{ops::Range, sync::Arc};

use codemirror_rs::{
    Assoc, EditorState, Extension, LanguageData, Transaction,
    commands::CommentTokens,
    language::{
        IndentOptions, TagModifier,
        fold::foldable_in_state,
        get_indentation,
        markdown::{
            MarkdownCodeLanguages, MarkdownConfig, MarkdownParserConfig, markdown_snapshot,
            markdown_with_parser, plan_markdown_refresh,
        },
    },
    language_data::{
        CatalogLanguageExt, LANGUAGES, ScriptCompletionSource, SupportedDocument,
        deferred_catalog_code_languages,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn styles(snapshot: &SupportedDocument, range: Range<usize>) -> Vec<&str> {
    snapshot
        .highlights(0..snapshot.text().len())
        .unwrap()
        .into_iter()
        .filter(|span| span.range.start <= range.start && range.end <= span.range.end)
        .flat_map(|span| span.tags)
        .filter_map(|tag| match tag.name() {
            name @ ("heading1" | "tagName" | "string" | "monospace") => Some(name),
            "variableName" if tag.modifiers().contains(&TagModifier::Definition) => {
                Some("variableDefinition")
            }
            _ => None,
        })
        .collect()
}

fn probe_range(probe: &Value) -> Range<usize> {
    let [start, end]: [usize; 2] = serde_json::from_value(probe["range"].clone()).unwrap();
    start..end
}

fn check(state: &EditorState, row: &Value) {
    let snapshot = markdown_snapshot(state).unwrap();
    for probe in row["folds"].as_array().unwrap() {
        let [start, end]: [usize; 2] = serde_json::from_value(probe["line"].clone()).unwrap();
        let range = foldable_in_state(state, start, end).map(|range| [range.start, range.end]);
        assert_eq!(json!(range), probe["range"], "fold at {start}..{end}");
    }
    for probe in row["indents"].as_array().unwrap() {
        let at: usize = serde_json::from_value(probe["at"].clone()).unwrap();
        let stock = get_indentation(state, at, IndentOptions::default(), None).unwrap();
        let customized = get_indentation(
            state,
            at,
            IndentOptions {
                override_indentation: Some(&|_| Some(7)),
                ..IndentOptions::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(json!(stock), probe["stock"], "indent at {at}");
        assert_eq!(
            json!(customized),
            probe["override"],
            "indent override at {at}"
        );
    }
    for probe in row["probes"].as_array().unwrap() {
        let range = probe_range(probe);
        let needle = probe["needle"].as_str().unwrap();
        assert_eq!(
            state.text().slice(range.clone()),
            Some(needle.trim_start_matches('/'))
        );
        assert_eq!(
            json!(styles(&snapshot, range.clone())),
            probe["styles"],
            "{}: {needle} at {range:?} ({})",
            row["label"],
            probe["node"],
        );
        if !probe["markers"].is_null() {
            let at = serde_json::from_value(probe["at"].clone()).unwrap();
            for side in [Assoc::Before, Assoc::After] {
                assert_eq!(
                    json!(state.language_data_at::<&str>("fenceProbe", at, side)),
                    probe["markers"],
                    "{needle} at {at} {side:?}",
                );
                assert!(
                    state
                        .language_data_at::<ScriptCompletionSource>("autocomplete", at, side)
                        .is_empty()
                );
                let comments: Vec<_> = snapshot
                    .data_at(at, side)
                    .iter()
                    .filter_map(|data| {
                        let tokens = data.get::<CommentTokens>("commentTokens")?;
                        Some((tokens.line, tokens.block))
                    })
                    .collect();
                assert_eq!(
                    json!(comments),
                    probe["comments"],
                    "snapshot defaults for {needle} {side:?}"
                );
            }
        }
    }
}

#[test]
fn deferred_markdown_fences_keep_stock_html_and_script_mounts() {
    let mut rows = include_str!("fixtures/markdown_catalog_nested.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let positive = rows.next().unwrap();
    let negative = rows.next().unwrap();
    assert_eq!(positive["label"], "markdown");
    assert_eq!(negative["label"], "md");
    assert!(rows.next().is_none());

    let load = |name| {
        LANGUAGES
            .iter()
            .find(|entry| entry.name == name)
            .unwrap()
            .catalog_support_load()
            .unwrap()
    };
    let markdown_load = load("Markdown");
    assert!(markdown_load.pending_load().is_none());
    let config = MarkdownConfig {
        complete_html_tags: false,
        ..Default::default()
    };
    let host = |code_languages| {
        markdown_with_parser(
            config,
            MarkdownParserConfig {
                code_languages: Some(code_languages),
                ..Default::default()
            },
        )
    };
    let deferred = host(deferred_catalog_code_languages(None));
    let source = positive["source"].as_str().unwrap();
    let cold = EditorState::with_extensions(source, deferred.clone()).unwrap();
    let original = markdown_snapshot(&cold).unwrap();
    assert!(plan_markdown_refresh(&cold).unwrap().is_none());
    assert!(markdown_load.pending_load().is_some());
    let marker = |name| {
        let support = load(name).load().now_or_never().unwrap().unwrap();
        support
            .catalog_data_facet()
            .unwrap()
            .of(LanguageData::default().with("fenceProbe", name))
    };
    let markers = Extension::group([marker("Markdown"), marker("HTML"), marker("JavaScript")]);
    let mut published = cold.clone();
    published
        .update(plan_markdown_refresh(&cold).unwrap().unwrap())
        .unwrap();
    published
        .update(Transaction::default().with_effects([markers.clone().append()]))
        .unwrap();
    assert!(!Arc::ptr_eq(
        &original,
        &markdown_snapshot(&published).unwrap()
    ));
    assert!(Arc::ptr_eq(&original, &markdown_snapshot(&cold).unwrap()));
    assert!(styles(&original, probe_range(&positive["probes"][0])).is_empty());
    // Check highlighting before data to distinguish dropped parser config from a missing facet.
    let nested = markdown_snapshot(&published).unwrap();
    assert_eq!(
        styles(&nested, probe_range(&positive["probes"][1])),
        ["tagName"]
    );
    check(&published, &positive);

    for row in [&positive, &negative] {
        let warm = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            Extension::group([deferred.clone(), markers.clone()]),
        )
        .unwrap();
        check(&warm, row);
    }

    let eager = EditorState::with_extensions(
        source,
        host(MarkdownCodeLanguages::Catalog(LANGUAGES.into())),
    )
    .unwrap();
    let snapshot = markdown_snapshot(&eager).unwrap();
    let probe = |index: usize| styles(&snapshot, probe_range(&positive["probes"][index]));
    assert_eq!(probe(0), ["heading1"]);
    assert!(probe(1).is_empty());
    assert!(probe(2).is_empty());
    assert_eq!(probe(5), ["monospace"]);
}
