//! Replay Find Previous over the pinned Search 6.7.3 reverse literal windows.

use codemirror_rs::{
    EditorSelection, EditorState, Extension, Text, Transaction,
    language::line_projection::editor_line_extension,
    search::{self, SearchOptions, SearchQuery},
};
use serde_json::{Value, json};

#[test]
fn reverse_literal_chunks_omit_split_utf16_pairs() {
    let mut differences = Vec::new();
    for row in include_str!("fixtures/search_literal_reverse_chunks.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "search")
    {
        let id = row["id"].as_str().unwrap();
        let prefix = row["prefix"].as_str().unwrap();
        let fill = row["fill"].as_str().unwrap();
        let count = serde_json::from_value(row["count"].clone()).unwrap();
        let source = format!("{prefix}{}", fill.repeat(count));
        let at = serde_json::from_value(row["at"].clone()).unwrap();
        let options = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let query = SearchQuery::new(row["query"].as_str().unwrap(), options).unwrap();
        let mut state = EditorState::create_from_text(
            Text::new(&source),
            Some(EditorSelection::single(at, at)),
            Extension::group([search::extension(options), editor_line_extension()]),
        )
        .unwrap();
        let unrestricted: Vec<_> = query
            .in_state(&state)
            .cursor(0..source.len())
            .unwrap()
            .map(|hit| [hit.range.start, hit.range.end])
            .collect();
        assert_eq!(json!(unrestricted), row["matches"], "{id}");
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let next = search::find_previous(&state);
        let handled = next.is_some();
        if let Some(next) = next {
            state.update(next).unwrap();
        }
        let main = state.selection().main();
        let actual = json!([handled, [main.anchor(), main.head()]]);
        let expected = json!([row["handled"], row["selection"]]);
        if actual != expected {
            differences.push(format!("{id}: expected {expected}, got {actual}"));
        }
        assert_eq!(state.text().as_str(), source, "{id}");
    }
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));
}
