//! Replay Find Next and Previous from the pinned Search 6.7.3 browser build.

use codemirror_rs::{
    EditorSelection, EditorState, Extension, Text, Transaction,
    language::line_projection::editor_line_extension,
    search::{self, SearchOptions, SearchQuery},
};
use serde_json::Value;

#[test]
fn literal_wrap_does_not_expand_a_split_utf16_pair() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/search_literal_wrap_boundaries.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let at = usize::try_from(row["at"].as_u64().unwrap()).unwrap();
        let options = SearchOptions {
            case_sensitive: true,
            ..Default::default()
        };
        let query = SearchQuery::new(row["query"].as_str().unwrap(), options).unwrap();
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(at, at)),
            Extension::group([search::extension(options), editor_line_extension()]),
        )
        .unwrap();
        assert_eq!(
            query
                .in_state(&state)
                .cursor(0..source.len())
                .unwrap()
                .next()
                .unwrap()
                .range,
            0..source.len(),
            "{name}: the unrestricted query must match the full text"
        );
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let result = match row["direction"].as_str().unwrap() {
            "next" => search::find_next(&state),
            "previous" => search::find_previous(&state),
            other => panic!("unexpected direction {other}"),
        };
        let handled = result.is_some();
        if let Some(tx) = result {
            state.update(tx).unwrap();
        }
        let main = state.selection().main();
        let actual = (handled, [main.anchor(), main.head()]);
        let expected = (
            row["handled"].as_bool().unwrap(),
            serde_json::from_value(row["selection"].clone()).unwrap(),
        );
        if actual != expected {
            mismatches.push(format!("{name}: expected {expected:?}, got {actual:?}"));
        }
        assert_eq!(state.text().as_str(), source, "{name}");
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}
