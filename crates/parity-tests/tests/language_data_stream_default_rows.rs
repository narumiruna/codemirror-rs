use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorState, Extension, LanguageData, Transaction,
    language_data::{
        CatalogLanguageExt, LANGUAGES, LanguageDescription, NativeLanguageSupport,
        attached_language_snapshot,
    },
};
use serde_json::{Value, json};

fn load(description: &LanguageDescription) -> Arc<NativeLanguageSupport> {
    let mut future = description.catalog_support_load().unwrap().load();
    let Poll::Ready(Ok(support)) =
        Pin::new(&mut future).poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("{} did not finish loading", description.name);
    };
    support
}

fn replay() -> impl Iterator<Item = Value> {
    include_str!("fixtures/language_data_stream_default_rows.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn stock_stream_catalog_has_default_rows_only_when_the_pin_does() {
    let mut streams = 0;
    let mut without_default = Vec::new();
    for entry in LANGUAGES {
        let support = load(entry);
        let Some(facet) = support.stream_data_facet() else {
            continue;
        };
        streams += 1;
        let state = EditorState::with_extensions("x\n", support.extension().unwrap()).unwrap();
        let rows = state.language_data_objects(0, Assoc::After);
        let facet_rows = facet.read(&state);
        assert!(rows.len() <= 1, "{}", entry.name);
        assert_eq!(rows.len(), facet_rows.len(), "{}", entry.name);
        assert!(rows.iter().zip(facet_rows).all(|(a, b)| Arc::ptr_eq(a, &b)));
        if rows.is_empty() {
            without_default.push(entry.name);
        }
    }
    assert_eq!(
        json!({"streams": streams, "withoutDefault": without_default}),
        replay().next().unwrap(),
    );
}

#[test]
fn no_default_row_does_not_hide_configured_rows_for_http() {
    let support = load(LanguageDescription::match_name(LANGUAGES, "HTTP", false).unwrap());
    let facet = support.stream_data_facet().unwrap();
    let language = Compartment::new();
    let config = Compartment::new();
    let mut state = EditorState::with_extensions(
        "x\n",
        Extension::group([
            language.of(support.extension().unwrap()),
            config.of(Extension::default()),
        ]),
    )
    .unwrap();
    let mut expected = replay().skip(1);
    let mut observe = |stage, state: &EditorState| {
        let probes: Vec<_> = [0, state.text().len()]
            .into_iter()
            .flat_map(|at| [Assoc::Before, Assoc::After].map(|side| (at, side)))
            .map(|(at, side)| {
                state
                    .language_data_objects(at, side)
                    .iter()
                    .map(|row| row.get::<&'static str>("test").copied())
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(
            json!({"stage": stage, "probes": probes}),
            expected.next().unwrap()
        );
    };
    let original = attached_language_snapshot(&state).unwrap();
    observe("initial", &state);
    for (stage, row) in [
        ("empty", LanguageData::default()),
        ("configured", LanguageData::default().with("test", "custom")),
    ] {
        state
            .update(Transaction::default().with_effects([config.reconfigure(facet.of(row))]))
            .unwrap();
        assert!(Arc::ptr_eq(
            &original,
            &attached_language_snapshot(&state).unwrap()
        ));
        observe(stage, &state);
    }
    let mut detached = state.clone();
    let changes = ChangeSet::single(Change::new(0..1, "y")).unwrap();
    state.update(Transaction::new(changes)).unwrap();
    observe("edited", &state);
    state
        .update(Transaction::default().with_effects([config.reconfigure(Extension::default())]))
        .unwrap();
    observe("unconfigured", &state);
    detached
        .update(Transaction::default().with_effects([language.reconfigure(Extension::default())]))
        .unwrap();
    assert!(attached_language_snapshot(&detached).is_none());
    observe("detached", &detached);
    assert!(expected.next().is_none());
}
