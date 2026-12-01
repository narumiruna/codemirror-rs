//! Replay surrogate-category queries over scalar-only text in @codemirror/search 6.7.3.

use codemirror_rs::{
    EditorState, Text, Transaction,
    search::{self, CursorOptions, RegExpCursor, SearchError, SearchOptions, SearchQuery},
    view::ANNOUNCE,
};
use serde_json::{Value, json};

fn rows(kind: &'static str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_regexp_surrogate_property.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

#[test]
fn surrogate_categories_compose_with_ranges_classes_and_captures() {
    for row in rows("cursor") {
        let pattern = row["pattern"].as_str().unwrap();
        let text = Text::new(row["doc"].as_str().unwrap());
        let options = CursorOptions {
            ignore_case: row["ignoreCase"].as_bool().unwrap(),
            ..CursorOptions::default()
        };
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let actual: Vec<_> = RegExpCursor::in_range(&text, pattern, from..to, options)
            .unwrap_or_else(|error| panic!("{pattern}: {error}"))
            .map(|found| json!([found.range.start, found.range.end, found.captures]))
            .collect();
        assert_eq!(json!(actual), row["matches"], "{pattern}");
    }
}

#[test]
fn surrogate_categories_still_require_ecmascript_aliases_and_class_syntax() {
    for row in rows("invalid") {
        let pattern = row["pattern"].as_str().unwrap();
        let text = Text::new(row["doc"].as_str().unwrap());
        assert!(
            matches!(
                RegExpCursor::new(&text, pattern),
                Err(SearchError::InvalidRegExp(_))
            ),
            "{pattern}"
        );
    }
}

#[test]
fn replace_all_preserves_the_unset_surrogate_capture() {
    for row in rows("replace") {
        let options = SearchOptions {
            regexp: true,
            ..SearchOptions::default()
        };
        let query = SearchQuery::new(row["pattern"].as_str().unwrap(), options)
            .unwrap()
            .with_replacement(row["replace"].as_str().unwrap());
        let mut state =
            EditorState::with_extensions(row["doc"].as_str().unwrap(), search::extension(options))
                .unwrap();
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let tx = search::replace_all(&state).unwrap();
        let changes: Vec<_> = tx
            .changes()
            .changes()
            .map(|(range, insert)| json!([range.start, range.end, insert]))
            .collect();
        let announce: Vec<_> = tx
            .effects()
            .iter()
            .filter_map(|effect| effect.get(&ANNOUNCE))
            .collect();
        assert_eq!(json!(changes), row["changes"]);
        assert_eq!(json!(announce), row["announce"]);
        state.update(tx).unwrap();
        assert_eq!(state.text().as_str(), row["after"].as_str().unwrap());
    }
}
