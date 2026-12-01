use codemirror_rs::{
    EditorState, Extension, LINE_SEPARATOR, Transaction,
    search::{self, SearchOptions, SearchQuery},
    view::ANNOUNCE,
};
use serde_json::Value;

#[test]
fn find_next_announces_content_cr_when_the_separator_is_lf() {
    for line in include_str!("fixtures/search_announcement_lf.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let separator = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([search::extension(SearchOptions::default()), separator]),
        )
        .unwrap();
        let query = SearchQuery::new(
            row["query"].as_str().unwrap(),
            SearchOptions {
                regexp: row["regexp"].as_bool().unwrap(),
                ..SearchOptions::default()
            },
        )
        .unwrap();
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let transaction = search::find_next(&state).unwrap();
        let [start, end]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        assert_eq!(
            transaction.selection().unwrap().main().range(),
            start..end,
            "{id}"
        );
        let message = transaction
            .effects()
            .iter()
            .find_map(|effect| effect.get(&ANNOUNCE))
            .unwrap();
        assert_eq!(message, row["message"].as_str().unwrap(), "{id}");
    }
}
