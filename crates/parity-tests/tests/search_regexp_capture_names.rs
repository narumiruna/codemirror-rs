//! Compare ECMAScript capture-name syntax and numbered replacements with pinned Search.

use codemirror_rs::{
    EditorState, Text, Transaction,
    search::{self, RegExpCursor, SearchOptions, SearchQuery},
};
use serde_json::{Value, json};

fn fixtures(kind: &'static str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_regexp_capture_names.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

#[test]
fn ecmascript_capture_names_keep_numbered_cursor_captures_and_replacements() {
    for row in fixtures("search") {
        let id = row["id"].as_str().unwrap();
        let doc = row["doc"].as_str().unwrap();
        let options = SearchOptions {
            regexp: true,
            ..SearchOptions::default()
        };
        let query = SearchQuery::new(row["pattern"].as_str().unwrap(), options)
            .unwrap_or_else(|err| panic!("{id}: {err}"))
            .with_replacement(row["replace"].as_str().unwrap());
        let mut state = EditorState::with_extensions(doc, search::extension(options)).unwrap();
        let matches: Vec<Value> = query
            .in_state(&state)
            .cursor(0..doc.len())
            .unwrap()
            .map(|hit| {
                let mut fields = vec![json!(hit.range.start), json!(hit.range.end)];
                fields.extend(hit.captures.into_iter().map(|capture| json!(capture)));
                json!(fields)
            })
            .collect();
        assert_eq!(json!(matches), row["matches"], "{id}");

        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let replace = search::replace_all(&state).unwrap();
        state.update(replace).unwrap();
        assert_eq!(
            state.text().as_str(),
            row["after"].as_str().unwrap(),
            "{id}"
        );
    }
}

#[test]
fn invalid_capture_names_stay_invalid() {
    let text = Text::new("xy");
    for row in fixtures("invalid") {
        let pattern = row["pattern"].as_str().unwrap();
        assert!(RegExpCursor::new(&text, pattern).is_err(), "{pattern}");
    }
}
