use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::line_projection::editor_line_extension,
    search::{
        self, SearchOptions, SearchQuery, find_next, get_search_query, match_announcement,
        set_search_query,
    },
    view::ANNOUNCE,
};
use serde_json::Value;

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn search_queries_and_announcements_use_the_output_separator() {
    for line in include_str!("fixtures/search_output_separators.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let raw = row["source"].as_str().unwrap();
        let separator = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
        let name = row["name"].as_str().unwrap();
        if row["kind"] == "query" {
            let selection = EditorSelection::single(0, raw.len());
            let extensions = Extension::group([
                separator,
                search::extension(SearchOptions {
                    literal: row["literal"].as_bool().unwrap(),
                    ..SearchOptions::default()
                }),
            ]);
            // Keep raw source bytes. Appending search derives the query from this selection.
            let mut state = EditorState::new(raw);
            state
                .update(Transaction::default().with_selection(selection))
                .unwrap();
            state
                .update(Transaction::default().with_effects([extensions.append()]))
                .unwrap();
            assert_eq!(
                get_search_query(&state).search(),
                row["search"].as_str().unwrap(),
                "{name}"
            );
            assert_eq!(state.text().as_str(), raw);
        } else {
            let mut state = EditorState::with_extensions(
                raw,
                Extension::group([
                    separator,
                    search::extension(SearchOptions::default()),
                    editor_line_extension(),
                ]),
            )
            .unwrap();
            let query = SearchQuery::new(
                row["query"].as_str().unwrap(),
                SearchOptions {
                    regexp: true,
                    ..SearchOptions::default()
                },
            )
            .unwrap();
            state
                .update(Transaction::default().with_effects([set_search_query(query)]))
                .unwrap();
            let expected = byte(&row["range"][0])..byte(&row["range"][1]);
            let effect = match_announcement(&state, &expected);
            let announcement = effect.get(&ANNOUNCE).unwrap();
            let transaction = find_next(&state).unwrap();
            assert_eq!(
                transaction.selection().unwrap().main().range(),
                expected,
                "{name}"
            );
            assert_eq!(
                transaction
                    .effects()
                    .iter()
                    .find_map(|effect| effect.get(&ANNOUNCE)),
                Some(announcement)
            );
            assert_eq!(
                announcement.as_str(),
                row["message"].as_str().unwrap(),
                "{name}"
            );
        }
    }
}
