use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, LanguageData,
    Precedence, Transaction,
    commands::CommentTokens,
    language::lezer::LanguageFacet,
    language_data::{
        CatalogLanguageExt, CloseBracketData, LANGUAGES, LanguageDescription,
        NativeLanguageSupport, attached_language_snapshot,
    },
};
use serde_json::{Value, json};

fn load(name: &str) -> Arc<NativeLanguageSupport> {
    let description = LanguageDescription::match_name(LANGUAGES, name, false).unwrap();
    let mut load = description.catalog_support_load().unwrap().load();
    let Poll::Ready(Ok(support)) =
        Pin::new(&mut load).poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("stock catalog loader did not finish");
    };
    support
}

fn replay() -> impl Iterator<Item = Value> {
    include_str!("fixtures/language_data_stream_facets.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn editor_queries_keep_the_stock_stream_row_across_updates() {
    let support = load("ClojureScript");
    let mut state = EditorState::with_extensions("(🦀)\n", support.extension().unwrap()).unwrap();
    let row = |state: &EditorState| state.language_data_objects(0, Assoc::After).pop().unwrap();
    let stock = row(&state);
    state
        .update(Transaction::default().with_selection(EditorSelection::single(5, 5)))
        .unwrap();
    let after_selection = Arc::ptr_eq(&stock, &row(&state));
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(5..5, "x")).unwrap(),
        ))
        .unwrap();
    let after_edit = Arc::ptr_eq(&stock, &row(&state));
    assert_eq!(
        json!([after_selection, after_edit]),
        replay().next().unwrap()["stable"],
    );
}

fn configure(
    facet: &LanguageFacet,
    line: &'static str,
    brackets: Option<&'static [&'static str]>,
) -> Extension {
    let mut data = LanguageData::default().with(
        "commentTokens",
        CommentTokens {
            line: Some(line),
            block: None,
        },
    );
    if let Some(brackets) = brackets {
        data = data.with(
            "closeBrackets",
            CloseBracketData {
                brackets: Some(brackets),
                ..Default::default()
            },
        );
    }
    facet.of(data)
}

#[test]
fn configured_stream_data_uses_the_active_catalog_descriptions_facet() {
    let clojure = load("Clojure");
    let edn = load("edn");
    assert_eq!(clojure.language(), edn.language());
    let clojure_data = clojure.stream_data_facet().unwrap();
    let edn_data = edn.stream_data_facet().unwrap();
    assert_ne!(clojure_data.id(), edn_data.id());
    assert_eq!(
        load("Clojure").stream_data_facet().unwrap().id(),
        clojure_data.id(),
    );
    assert!(clojure.language().support().stream_data_facet().is_none());
    assert!(load("JSON").stream_data_facet().is_none());

    let language = Compartment::new();
    let config = Compartment::new();
    let mut state = EditorState::with_extensions(
        "(🦀)\n",
        Extension::group([
            language.of(clojure.extension().unwrap()),
            config.of(Extension::group([
                configure(clojure_data, ";regular", Some(&["("])),
                configure(clojure_data, ";high", Some(&[])).with_precedence(Precedence::High),
            ])),
            configure(edn_data, ";edn", Some(&["["])),
        ]),
    )
    .unwrap();
    let mut expected = replay().skip(1);
    let mut observe = |stage, state: &EditorState| {
        let positions = [
            0,
            state.text().line(1).unwrap().range.end,
            state.text().len(),
        ];
        let probes: Vec<_> = positions
            .into_iter()
            .flat_map(|pos| [Assoc::Before, Assoc::After].map(|side| (pos, side)))
            .map(|(pos, side)| {
                let comments: Vec<_> = state
                    .language_data_at::<CommentTokens>("commentTokens", pos, side)
                    .into_iter()
                    .map(|tokens| tokens.line)
                    .collect();
                let brackets: Vec<_> = state
                    .language_data_at::<CloseBracketData>("closeBrackets", pos, side)
                    .into_iter()
                    .map(|config| config.brackets)
                    .collect();
                json!({"comments": comments, "brackets": brackets})
            })
            .collect();
        assert!(state.language_data_objects(2, Assoc::After).is_empty());
        assert_eq!(
            json!({"stage": stage, "probes": probes}),
            expected.next().unwrap()
        );
    };
    observe("configured Clojure", &state);
    let retained = state.clone();
    let original = attached_language_snapshot(&state).unwrap();
    state
        .update(
            Transaction::default().with_effects([config.reconfigure(configure(
                clojure_data,
                ";reconfigured",
                None,
            ))]),
        )
        .unwrap();
    assert!(Arc::ptr_eq(
        &original,
        &attached_language_snapshot(&state).unwrap()
    ));
    observe("reconfigure data only", &state);

    let changes = ChangeSet::single(Change::new(5..5, "λ")).unwrap();
    state
        .update(
            Transaction::new(changes)
                .with_effects([language.reconfigure(edn.extension().unwrap())]),
        )
        .unwrap();
    observe("switch to edn with edit", &state);
    state
        .update(Transaction::default().with_effects([language.reconfigure(Extension::default())]))
        .unwrap();
    observe("detach", &state);
    observe("retained Clojure", &retained);
    assert!(expected.next().is_none());
}
