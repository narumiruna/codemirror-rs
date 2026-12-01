//! Pinned @codemirror/search 6.7.3 Find marks in Chromium with fixed viewport geometry.

use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    line_projection::editor_line_extension,
    search::{self, SearchOptions, SearchPanelInput, SearchQuery},
    view::Viewport,
};
use serde_json::{Value, json};

#[test]
fn literal_highlight_omits_scalars_split_by_utf16_margins() {
    let mut differences = Vec::new();
    for line in include_str!("fixtures/search_literal_highlight_boundaries.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let source = row["doc"].as_str().unwrap();
        let [anchor, head]: [usize; 2] = serde_json::from_value(row["selection"].clone()).unwrap();
        let line_policy = if row["explicit"] == true {
            LINE_SEPARATOR.of("\r\n".into())
        } else {
            editor_line_extension()
        };
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(anchor, head)),
            Extension::group([line_policy, search::extension(SearchOptions::default())]),
        )
        .unwrap();
        state
            .update(search::open_search_panel(&state, SearchPanelInput::Missing).unwrap())
            .unwrap();

        let visits = Arc::new(Mutex::new(Vec::new()));
        let track = Arc::clone(&visits);
        let query = SearchQuery::new(row["query"].as_str().unwrap(), SearchOptions::default())
            .unwrap()
            .with_test(move |found, _| {
                track
                    .lock()
                    .unwrap()
                    .push([found.range.start, found.range.end]);
                true
            });
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let [from, to]: [usize; 2] = serde_json::from_value(row["visible"].clone()).unwrap();
        let viewport = Viewport::around(state.text(), std::iter::once(from..to)).unwrap();
        let marks: Vec<_> = search::highlight_search_matches(&state, &viewport)
            .unwrap()
            .iter(0)
            .map(|mark| json!([mark.from, mark.to, mark.value.class()]))
            .collect();
        let actual = json!({"visits": *visits.lock().unwrap(), "marks": marks});
        if actual != row["expected"] {
            differences.push(format!("{id}: expected {}, got {actual}", row["expected"]));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
