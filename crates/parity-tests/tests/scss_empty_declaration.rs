use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, Text, Transaction,
    autocomplete::session::SourceResult,
    language::{
        css::CssPropertySnapshot,
        sass::{SassDialect, SassDocument, sass_completion_source_with_properties},
    },
    language_data::{
        CatalogLanguageExt, LANGUAGES, LanguageDescription, NativeSyntax,
        StylesheetCompletionSource, attached_language_snapshot,
    },
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn errors(doc: &SassDocument) -> Value {
    json!(
        doc.nodes()
            .filter(|node| node.is_error())
            .map(|error| {
                let range = error.range();
                let parent = error.parent().unwrap();
                let next = parent.parent().and_then(|list| {
                    list.children()
                        .skip_while(|child| {
                            child.name() != parent.name() || child.range() != parent.range()
                        })
                        .nth(1)
                });
                (
                    parent.name(),
                    range.start,
                    range.end,
                    next.map(|node| node.name()),
                    next.map(|node| node.range().start),
                )
            })
            .collect::<Vec<_>>()
    )
}

fn completion(result: Option<SourceResult>, probe: &Value) -> Value {
    result.map_or(Value::Null, |result| {
        let item = result
            .options
            .iter()
            .find(|item| item.label == probe[4].as_str().unwrap());
        item.map_or(Value::Null, |item| {
            json!([
                probe[0],
                probe[1],
                result.from,
                result.to,
                item.label,
                item.kind,
                item.insert
            ])
        })
    })
}

#[test]
fn scss_preserves_completion_when_an_edit_empties_a_declaration() {
    let mut rows = include_str!("fixtures/scss_empty_declaration.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = rows.next().unwrap();
    let properties = || {
        CssPropertySnapshot::from_style_keys(
            meta["keys"]
                .as_array()
                .unwrap()
                .iter()
                .map(|key| key.as_str().unwrap()),
        )
    };
    let dialect = SassDialect::Scss;
    let scss = LanguageDescription::match_name(LANGUAGES, "SCSS", false).unwrap();
    let load = scss.catalog_support_load().unwrap();
    let Poll::Ready(Ok(support)) = pin!(load.load()).poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("expected the stock SCSS bundle");
    };
    let extensions = Extension::group([support.extension().unwrap(), properties().extension()]);
    let properties = properties();
    let mut state = EditorState::new("");
    for row in rows {
        let source = row["source"].as_str().unwrap();
        let label = format!("{} {}", row["name"], row["step"]);
        if let Some(change) = row["change"].as_array() {
            let edit = Change::new(
                byte(&change[0])..byte(&change[1]),
                change[2].as_str().unwrap(),
            );
            state
                .update(Transaction::new(ChangeSet::single(edit).unwrap()))
                .unwrap();
        } else {
            state = EditorState::with_extensions(source, extensions.clone()).unwrap();
        }
        let snapshot = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Sass(attached) = snapshot.syntax() else {
            panic!("expected SCSS");
        };
        let fresh = SassDocument::parse(Text::new(source), dialect);
        for doc in [&fresh, attached] {
            assert_eq!(doc.text().as_str(), source, "{label}");
            assert_eq!(
                errors(doc),
                row["errors"],
                "{label}: errors and following delimiter"
            );
        }
        for probe in row["completion"].as_array().unwrap() {
            let at = byte(&probe[0]);
            let explicit = probe[1].as_bool().unwrap();
            let sources = state.language_data_at::<StylesheetCompletionSource>(
                "autocomplete",
                at,
                Assoc::Before,
            );
            let [installed] = sources.as_slice() else {
                panic!("expected one SCSS source");
            };
            let direct = sass_completion_source_with_properties(&fresh, at, explicit, &properties);
            for result in [direct, installed(&state, at, explicit)] {
                assert_eq!(
                    completion(result, probe),
                    *probe,
                    "{label}: completion at {at}"
                );
            }
        }
    }
}
