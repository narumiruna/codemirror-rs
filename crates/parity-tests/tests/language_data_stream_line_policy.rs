use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language_data::{
        CatalogLanguageExt, LANGUAGES, LanguageDescription, attached_language_snapshot,
    },
};
use serde_json::{Value, json};

#[test]
fn loaded_stream_mode_uses_the_editors_line_policy() {
    let entry = LanguageDescription::match_filename(LANGUAGES, "review.diff").unwrap();
    let mut load = entry.catalog_support_load().unwrap().load();
    let Poll::Ready(Ok(support)) =
        Pin::new(&mut load).poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("bundled diff support must load without I/O");
    };
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "fixtures/language_data_stream_line_policy.json"
    ))
    .unwrap();
    for case in cases {
        let separator = case["separator"].as_str();
        let mut state = EditorState::with_extensions(
            case["initial"].as_str().unwrap(),
            Extension::group([
                support.extension().unwrap(),
                separator.map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into())),
            ]),
        )
        .unwrap();
        let observe = |state: &EditorState| {
            let doc = attached_language_snapshot(state).unwrap();
            assert_eq!(doc.text(), state.text());
            let spans: Vec<_> = doc
                .highlights(0..doc.text().len())
                .unwrap()
                .into_iter()
                .map(|span| json!([span.range.start, span.range.end, span.tags[0].name()]))
                .collect();
            json!(spans)
        };
        let original = state.clone();
        assert_eq!(observe(&state), case["before"], "initial, {separator:?}");
        let at = usize::try_from(case["edit"][0].as_u64().unwrap()).unwrap();
        let change = Change::new(at..at, case["edit"][1].as_str().unwrap());
        state
            .update(Transaction::new(ChangeSet::single(change).unwrap()))
            .unwrap();
        assert_eq!(observe(&state), case["after"], "edited, {separator:?}");
        assert_eq!(
            observe(&original),
            case["before"],
            "retained, {separator:?}"
        );
    }
}
