use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    search::{self, SearchOptions, SearchQuery},
    view::{ANNOUNCE, SCROLL_INTO_VIEW},
};
use serde_json::{Value, json};

fn replay(next: bool) {
    for row in include_str!("fixtures/search_replacement_separators.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "command" && row["next"] == next)
    {
        let id = row["id"].as_str().unwrap();
        let spec = &row["query"];
        let query = SearchQuery::new(
            spec["search"].as_str().unwrap(),
            SearchOptions {
                regexp: spec["regexp"] == true,
                literal: spec["literal"] == true,
                ..SearchOptions::default()
            },
        )
        .unwrap()
        .with_replacement(spec["replace"].as_str().unwrap());
        let mut extensions = vec![search::extension(SearchOptions::default())];
        if let Some(separator) = row["separator"].as_str() {
            extensions.push(LINE_SEPARATOR.of(separator.to_owned()));
        }
        let [anchor, head] = serde_json::from_value::<[usize; 2]>(row["before"].clone()).unwrap();
        let mut state = EditorState::create(
            row["doc"].as_str().unwrap(),
            Some(EditorSelection::single(anchor, head)),
            Extension::group(extensions),
        )
        .unwrap();
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let tx = if next {
            search::replace_next(&state)
        } else {
            search::replace_all(&state)
        }
        .unwrap_or_else(|| panic!("no transaction: {id}"));
        let changes: Vec<_> = tx
            .changes()
            .changes()
            .map(|(range, text)| json!([range.start, range.end, text]))
            .collect();
        let announce: Vec<_> = tx
            .effects()
            .iter()
            .filter_map(|e| e.get(&ANNOUNCE))
            .collect();
        let scroll: Vec<_> = tx
            .effects()
            .iter()
            .filter_map(|e| e.get(&SCROLL_INTO_VIEW))
            .map(|target| [target.range.anchor(), target.range.head()])
            .collect();
        assert_eq!(json!(changes), row["changes"], "{id}");
        assert_eq!(json!(announce), row["announce"], "{id}");
        assert_eq!(json!(scroll), row["scroll"], "{id}");
        assert_eq!(json!(tx.user_event()), row["event"], "{id}");
        state.update(tx).unwrap();
        assert_eq!(json!(state.text().as_str()), row["after"], "{id}");
        assert_eq!(json!(state.text().line_count()), row["lineCount"], "{id}");
        let output = state.slice_doc(0..state.text().len()).unwrap();
        assert_eq!(json!(output), row["output"], "{id}");
        let main = state.selection().main();
        assert_eq!(
            json!([main.anchor(), main.head()]),
            row["selection"],
            "{id}"
        );
    }
}

#[test]
fn replace_all_parses_expanded_insertions_with_the_state_separator() {
    replay(false);
}

#[test]
fn replace_next_maps_the_next_selection_over_the_parsed_insertion() {
    replay(true);
}

#[test]
fn a_text_only_replacement_keeps_raw_insertions() {
    let query = SearchQuery::new("x", SearchOptions::default()).unwrap();
    let mut text = Text::new("🦀x");
    let changes = query.replace_all(&text, r"\r\nmid\r").unwrap();
    assert_eq!(
        changes.changes().collect::<Vec<_>>(),
        [(&(4..5), "\r\nmid\r")]
    );
    changes.apply_to(&mut text).unwrap();
    assert_eq!(text.as_str(), "🦀\r\nmid\r");
}
