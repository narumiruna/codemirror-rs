//! Compare captured numbered and named backreferences against `@codemirror/search` 6.7.3.

use codemirror_rs::{
    EditorState, Transaction,
    search::{self, CursorOptions, RegExpCursor, SearchError, SearchOptions, SearchQuery},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_regexp_captured_backreferences.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "search")
}

#[test]
fn captured_backreferences_match_pinned_cursors_and_replacements() {
    let mut mismatches = Vec::new();
    for row in rows() {
        let id = row["id"].as_str().unwrap();
        let doc = row["doc"].as_str().unwrap();
        let pattern = row["pattern"].as_str().unwrap();
        let ignore_case = row["ignoreCase"] == true;
        let options = SearchOptions {
            regexp: true,
            case_sensitive: !ignore_case,
            ..SearchOptions::default()
        };
        let mut state = EditorState::create(doc, None, search::extension(options)).unwrap();
        let query = SearchQuery::from_input(pattern, options)
            .with_replacement(row["replace"].as_str().unwrap());
        let range = 0..state.text().len();
        let direct = RegExpCursor::in_range(
            state.text(),
            pattern,
            range.clone(),
            CursorOptions {
                ignore_case,
                ..CursorOptions::default()
            },
        )
        .map(|cursor| {
            cursor
                .map(|hit| json!([hit.range.start, hit.range.end, hit.captures]))
                .collect::<Vec<_>>()
        });
        let editor = query.in_state(&state).cursor(range).map(|cursor| {
            cursor
                .map(|hit| json!([hit.range.start, hit.range.end, hit.captures]))
                .collect::<Vec<_>>()
        });
        let expected = serde_json::from_value(row["matches"].clone()).unwrap();
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let handled = if let Some(tx) = search::replace_all(&state) {
            state.update(tx).unwrap();
            true
        } else {
            false
        };
        if direct.as_ref() != Ok(&expected)
            || editor.as_ref() != Ok(&expected)
            || !handled
            || state.text().as_str() != row["after"]
        {
            eprintln!(
                "{id}: expected {expected:?} and replacement {}; direct={direct:?}, editor={editor:?}, handled={handled}, doc={:?}",
                row["after"],
                state.text().as_str()
            );
            mismatches.push(id.to_owned());
        }
    }
    assert!(mismatches.is_empty(), "mismatches: {mismatches:?}");
}

#[test]
fn captured_backreferences_still_require_a_small_static_bound() {
    let state = EditorState::new("");
    for pattern in [r"(a{12})(\1\1)", r"(?<n>a{12})(\k<n>\k<n>)"] {
        assert!(
            RegExpCursor::new(state.text(), pattern).is_ok(),
            "{pattern}"
        );
    }
    for pattern in [
        r"(a)(\1)+",                                // Unbounded repeat.
        r"(?<n>x)(\k<n>)+",                         // Unbounded repeat, named.
        r"(a{12})(\1\1)(\2\2)",                     // Third capture exceeds the budget.
        r"(?<n>a{12})(?<m>\k<n>\k<n>)(\k<m>\k<m>)", // Transitive named copy exceeds the budget.
        r"(?:(?<n>a{13})|(?<n>b{13}))(\k<n>c{3})",  // Expanded duplicate exceeds capture budget.
        r"(a)(\3)(b)",                              // Not yet parsed.
        r"(\k<n>)(?<n>b)",                          // Not yet parsed, named.
        r"(?:(?<n>a)(\k<n>)|(?<n>b))",              // One duplicate slot is not yet parsed.
        r"(a)(\2)",                                 // Still open.
        r"(\1(a))",                                 // The enclosing capture is still open.
        r"(?<n>x\k<n>)",                            // The named capture is still open.
    ] {
        assert!(
            matches!(
                RegExpCursor::new(state.text(), pattern),
                Err(SearchError::InvalidRegExp(_))
            ),
            "{pattern}"
        );
    }
}
