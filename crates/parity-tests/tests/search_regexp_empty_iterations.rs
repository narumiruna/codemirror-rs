//! Replay optional empty regex iterations against @codemirror/search 6.7.3.

use codemirror_rs::{
    EditorSelection, EditorState, Extension, Transaction,
    line_projection::editor_line_extension,
    search::{self, SearchMatch, SearchOptions, SearchQuery},
    view::{ANNOUNCE, SCROLL_INTO_VIEW},
};
use serde_json::{Value, json};

fn hit(found: SearchMatch<'_>, raw: &str) -> Value {
    assert!(found.precise);
    assert_eq!(found.text, &raw[found.range.clone()]);
    assert_eq!(found.captures[0], Some(found.text));
    let mut result = vec![json!(found.range.start), json!(found.range.end)];
    result.extend(found.captures.into_iter().map(|capture| json!(capture)));
    json!(result)
}

fn snapshot(mut state: EditorState, tx: Transaction) -> Value {
    let changes: Vec<_> = tx
        .changes()
        .changes()
        .map(|(range, insert)| json!([range.start, range.end, insert]))
        .collect();
    let announce: Vec<_> = tx
        .effects()
        .iter()
        .filter_map(|e| e.get(&ANNOUNCE))
        .cloned()
        .collect();
    let scroll: Vec<_> = tx
        .effects()
        .iter()
        .filter_map(|e| e.get(&SCROLL_INTO_VIEW))
        .map(|target| [target.range.anchor(), target.range.head()])
        .collect();
    let event = tx.user_event().map(str::to_owned);
    state.update(tx).unwrap();
    let selection = state.selection().main();
    json!({"changes": changes, "after": state.text().as_str(),
        "selection": [selection.anchor(), selection.head()], "announce": announce,
        "scroll": scroll, "event": event})
}

#[test]
fn bounded_empty_iterations_match_pinned_cursor_navigation_and_replacement() {
    for row in include_str!("fixtures/search_regexp_empty_iterations.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "search")
    {
        let id = row["id"].as_str().unwrap();
        let raw = row["raw"].as_str().unwrap();
        let options = SearchOptions {
            regexp: true,
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let mut state = EditorState::with_extensions(
            raw,
            Extension::group([editor_line_extension(), search::extension(options)]),
        )
        .unwrap();
        let query = SearchQuery::new(row["pattern"].as_str().unwrap(), options)
            .unwrap()
            .with_replacement(row["replace"].as_str().unwrap());
        let bound = query.in_state(&state);
        let matches: Vec<_> = bound
            .cursor(0..raw.len())
            .unwrap()
            .map(|found| hit(found, raw))
            .collect();
        assert_eq!(matches, *row["matches"].as_array().unwrap(), "cursor: {id}");
        assert_eq!(
            hit(bound.find_next(raw.len()..raw.len()).unwrap().unwrap(), raw),
            row["next"],
            "wrap next: {id}"
        );
        assert_eq!(
            hit(bound.find_previous(0..0).unwrap().unwrap(), raw),
            row["previous"],
            "wrap previous: {id}"
        );
        let selected = bound.cursor(0..raw.len()).unwrap().next().unwrap().range;
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let replacement = search::replace_all(&state).unwrap();
        assert_eq!(
            snapshot(state.clone(), replacement),
            row["replaceAll"],
            "replace all: {id}"
        );
        state
            .update(
                Transaction::default()
                    .with_selection(EditorSelection::single(selected.start, selected.end)),
            )
            .unwrap();
        let replacement = search::replace_next(&state).unwrap();
        assert_eq!(
            snapshot(state, replacement),
            row["replaceNext"],
            "replace next: {id}"
        );
    }
}
