use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    EditorState, Extension, LINE_SEPARATOR, Text,
    language::{
        fold::foldable_in_state,
        sql::{SqlDialect, SqlDocument},
    },
    language_data::{CatalogLanguageExt, LANGUAGES, LanguageDescription},
};
use serde_json::Value;

#[test]
fn sql_folds_use_the_first_logical_line_end() {
    for row in include_str!("fixtures/sql_statement_folds.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        if !case["separator"].is_null() {
            continue;
        }
        let id = case["id"].as_str().unwrap();
        let dialect = SqlDialect::from_export(case["dialect"].as_str().unwrap()).unwrap();
        let source = case["source"].as_str().unwrap();
        let doc = SqlDocument::parse_with_dialect(Text::new(source), dialect);
        assert!(!doc.is_recovered(), "{id}: expected a strict parse");
        for line in case["lines"].as_array().unwrap() {
            let (from, to, expected): (usize, usize, Option<[usize; 2]>) =
                serde_json::from_value(line.clone()).unwrap();
            assert_eq!(
                doc.foldable(from, to).map(|fold| [fold.start, fold.end]),
                expected,
                "{id}: line {from}..{to}"
            );
        }
    }
}

#[test]
fn explicit_sql_editor_lines_keep_lone_cr_inside_the_first_statement_line() {
    let entry = LanguageDescription::match_name(LANGUAGES, "SQL", false).unwrap();
    let load = entry.catalog_support_load().unwrap();
    let Poll::Ready(Ok(support)) = pin!(load.load()).poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("expected stock StandardSQL");
    };
    for row in include_str!("fixtures/sql_statement_folds.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let Some(separator) = case["separator"].as_str() else {
            continue;
        };
        let source = case["source"].as_str().unwrap();
        let state = EditorState::with_extensions(
            source,
            Extension::group([
                support.extension().unwrap(),
                LINE_SEPARATOR.of(separator.into()),
            ]),
        )
        .unwrap();
        for line in case["lines"].as_array().unwrap() {
            let (from, to, expected): (usize, usize, Option<[usize; 2]>) =
                serde_json::from_value(line.clone()).unwrap();
            assert_eq!(
                foldable_in_state(&state, from, to).map(|r| [r.start, r.end]),
                expected,
                "{}: line {from}..{to}",
                case["id"]
            );
        }
        assert_eq!(state.text().as_str(), source);
    }
}
