use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorState, Extension, LanguageData, Precedence,
    Transaction,
    commands::CommentTokens,
    language::markdown::{
        MarkdownCodeLanguages, MarkdownParserConfig, markdown_snapshot, markdown_with_parser,
        plan_markdown_refresh,
    },
    language_data::{
        CatalogLanguageExt, LANGUAGES, LanguageDescription, deferred_catalog_code_languages,
    },
};
use serde_json::{Value, json};

fn check(state: &EditorState, row: &Value) {
    let step = row["step"].as_str().unwrap();
    for probe in row["probes"].as_array().unwrap() {
        let at: usize = serde_json::from_value(probe[0].clone()).unwrap();
        for (side, expected) in [(Assoc::Before, &probe[1]), (Assoc::After, &probe[2])] {
            let rows = state.language_data_objects(at, side);
            let configured = state.language_data_at::<&str>("fenceProbe", at, side);
            let lines: Vec<_> = state
                .language_data_at::<CommentTokens>("commentTokens", at, side)
                .iter()
                .map(|tokens| tokens.line)
                .collect();
            let lists = state.language_data_at::<&[&str]>("autocomplete", at, side);
            assert_eq!(
                json!([rows.len(), configured, lines, lists.len()]),
                *expected,
                "{step}: byte {at}, {side:?}"
            );
        }
    }
}

#[test]
fn deferred_stream_fences_read_the_loaded_descriptions_data() {
    let rows: Vec<Value> = include_str!("fixtures/language_data_catalog_stream_fences.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    let [setup, pending, published, configured, edited, cleared] = rows.as_slice() else {
        panic!("expected six fixture rows");
    };
    let loads = ["Clojure", "edn", "HTTP"].map(|name| {
        LanguageDescription::match_name(LANGUAGES, name, false)
            .unwrap()
            .catalog_support_load()
            .unwrap()
    });
    assert!(loads.iter().all(|load| load.pending_load().is_none()));
    let source = setup["source"].as_str().unwrap();
    let slot = Compartment::new();
    let markdown = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(deferred_catalog_code_languages(None)),
            ..Default::default()
        },
    );
    let cold = EditorState::with_extensions(
        source,
        Extension::group([markdown.clone(), slot.of(Extension::default())]),
    )
    .unwrap();
    let original = markdown_snapshot(&cold).unwrap();
    assert!(plan_markdown_refresh(&cold).unwrap().is_none());
    check(&cold, pending);
    let [clojure, edn, http] = loads.map(|load| {
        assert!(load.support().is_none());
        let mut attempt = load.pending_load().unwrap();
        assert!(attempt.same_attempt(&load.load()));
        let Poll::Ready(Ok(support)) =
            Pin::new(&mut attempt).poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("bundled stream must load without I/O");
        };
        support.stream_data_facet().unwrap()
    });
    assert_ne!(clojure.id(), edn.id());
    assert!(http.base().is_none());
    check(&cold, pending);

    let refresh = plan_markdown_refresh(&cold).unwrap().unwrap();
    let mut state = cold.clone();
    state.update(refresh).unwrap();
    assert!(plan_markdown_refresh(&state).unwrap().is_none());
    assert_eq!(state.text(), cold.text());
    assert_eq!(state.selection(), cold.selection());
    check(&state, published);
    let stock = state.clone();
    let snapshot = markdown_snapshot(&stock).unwrap();
    assert!(!Arc::ptr_eq(&original, &snapshot));

    let data = Extension::group([
        clojure.of(LanguageData::default().with("fenceProbe", "clojure").with(
            "commentTokens",
            CommentTokens {
                line: Some(";clj"),
                block: None,
            },
        )),
        clojure
            .of(LanguageData::default().with("fenceProbe", "high"))
            .with_precedence(Precedence::High),
        edn.of(LanguageData::default().with("fenceProbe", "edn")),
        http.of(LanguageData::default().with("fenceProbe", "http")),
    ]);
    state
        .update(Transaction::default().with_effects([slot.reconfigure(data.clone())]))
        .unwrap();
    assert!(Arc::ptr_eq(&snapshot, &markdown_snapshot(&state).unwrap()));
    check(&state, configured);
    let retained = state.clone();
    let warm = EditorState::with_extensions(source, Extension::group([markdown, data])).unwrap();
    check(&warm, configured);

    let [from, to]: [usize; 2] =
        serde_json::from_value(json!([setup["change"][0], setup["change"][1]])).unwrap();
    let insert = setup["change"][2].as_str().unwrap();
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(from..to, insert)).unwrap(),
        ))
        .unwrap();
    check(&state, edited);
    let changed = markdown_snapshot(&state).unwrap();
    assert!(!Arc::ptr_eq(&snapshot, &changed));
    state
        .update(Transaction::default().with_effects([slot.reconfigure(Extension::default())]))
        .unwrap();
    assert!(Arc::ptr_eq(&changed, &markdown_snapshot(&state).unwrap()));
    check(&state, cleared);
    check(&retained, configured);
    check(&stock, published);
    assert!(Arc::ptr_eq(&original, &markdown_snapshot(&cold).unwrap()));
    check(&cold, pending);
    assert!(loads.iter().all(|load| load.pending_load().is_none()));

    // Stateless snapshot queries see only the retained defaults, not the
    // editor's configured rows. Compare identity in both catalog mount paths.
    for doc in [snapshot, markdown_snapshot(&warm).unwrap()] {
        for (text, facet) in [("def x", clojure), (":emoji", edn), ("HTTP/1.1", http)] {
            let at = source.find(text).unwrap();
            let rows = doc.data_at(at, Assoc::After);
            assert_eq!(rows.len(), usize::from(facet.base().is_some()), "{text}");
            if let Some(base) = facet.base() {
                assert!(Arc::ptr_eq(&rows[0], base), "{text}");
            }
        }
    }

    // Eager catalog selection has no loaded description handle to attach.
    let eager = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Catalog(LANGUAGES.into())),
            ..Default::default()
        },
    );
    let eager = EditorState::with_extensions(
        source,
        Extension::group([
            eager,
            clojure.of(LanguageData::default().with("fenceProbe", "ignored")),
        ]),
    )
    .unwrap();
    let at = source.find("def x").unwrap();
    assert!(
        eager
            .language_data_at::<&str>("fenceProbe", at, Assoc::After)
            .is_empty()
    );
}
