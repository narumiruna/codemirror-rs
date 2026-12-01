//! Pinned Chromium Find marks and candidates at a split right margin.

use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    line_projection::editor_line_extension,
    search::{self, SearchOptions, SearchPanelInput, SearchQuery},
    view::Viewport,
};
use serde_json::{Value, json};

#[test]
fn linewise_regexp_highlight_checks_the_clipped_right_edge() {
    let mut differences = Vec::new();
    for line in include_str!("fixtures/search_regexp_right_margin.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let source = row["doc"].as_str().unwrap();
        let [anchor, head]: [usize; 2] = serde_json::from_value(row["selection"].clone()).unwrap();
        let line_policy = if row["explicit"] == true {
            LINE_SEPARATOR.of("\r\n".into())
        } else {
            editor_line_extension()
        };
        let options = SearchOptions {
            regexp: true,
            case_sensitive: true,
            whole_word: row["wholeWord"] == true,
            ..SearchOptions::default()
        };
        let word_chars: Arc<str> = row["wordChars"].as_str().unwrap().into();
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(anchor, head)),
            Extension::group([
                line_policy,
                search::extension(options),
                search::word_characters(move |_, _| Some(Arc::clone(&word_chars))),
            ]),
        )
        .unwrap();
        state
            .update(search::open_search_panel(&state, SearchPanelInput::Missing).unwrap())
            .unwrap();
        let visits = Arc::new(Mutex::new(Vec::new()));
        let track = Arc::clone(&visits);
        let reject = row["reject"] == true;
        let query = SearchQuery::new(row["pattern"].as_str().unwrap(), options)
            .unwrap_or_else(|error| panic!("{id}: {error}"))
            .with_test(move |found, state| {
                assert_eq!(found.text, &state.text().as_str()[found.range.clone()]);
                track.lock().unwrap().push(json!([
                    found.range.start,
                    found.range.end,
                    found.captures
                ]));
                !reject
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
        assert_eq!(state.text().as_str(), source, "{id}");
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
