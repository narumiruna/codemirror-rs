//! Replay the pinned regex whole-word filter in cursor, navigation, and replacement paths.

use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, Transaction,
    line_projection::editor_line_extension,
    search::{self, SearchMatch, SearchOptions, SearchQuery, word_characters},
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
fn regex_whole_word_matches_pinned_cluster_context() {
    for row in include_str!("fixtures/search_regexp_whole_word.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "search")
    {
        let id = row["id"].as_str().unwrap();
        let byte = |key: &str| serde_json::from_value::<usize>(row[key].clone()).unwrap();
        let raw = row["raw"].as_str().unwrap();
        let head = byte("head");
        let extra: Arc<str> = row["extra"].as_str().unwrap().into();
        let rejected: Option<usize> = serde_json::from_value(row["reject"].clone()).unwrap();
        let options = SearchOptions {
            regexp: true,
            case_sensitive: true,
            whole_word: row["wholeWord"] == true,
            ..SearchOptions::default()
        };
        let visits = Arc::new(Mutex::new(Vec::new()));
        let log = visits.clone();
        let check = |action: &str, result: Value| {
            let visits = std::mem::take(&mut *visits.lock().unwrap());
            assert_eq!(
                json!({"result": result, "visits": visits}),
                row[action],
                "{action}: {id}"
            );
        };
        let query = SearchQuery::new(row["pattern"].as_str().unwrap(), options)
            .unwrap()
            .with_replacement(row["replace"].as_str().unwrap())
            .with_test(move |found, state| {
                assert_eq!(found.text, &state.text().as_str()[found.range.clone()]);
                log.lock()
                    .unwrap()
                    .push(json!([found.range.start, found.range.end, found.text]));
                Some(found.range.start) != rejected
            });
        let mut state = EditorState::with_extensions(
            raw,
            Extension::group([
                editor_line_extension(),
                search::extension(options),
                word_characters(move |_, pos| (pos == 1).then(|| extra.clone())),
            ]),
        )
        .unwrap();
        state
            .update(
                Transaction::default()
                    .with_selection(EditorSelection::single(head, head))
                    .with_effects([search::set_search_query(query.clone())]),
            )
            .unwrap();
        let bound = query.in_state(&state);
        let matches: Vec<_> = bound
            .cursor(byte("from")..byte("to"))
            .unwrap()
            .map(|found| hit(found, raw))
            .collect();
        check("cursor", json!(matches));
        let next = bound.find_next(raw.len()..raw.len()).unwrap();
        let first = next.as_ref().map(|found| found.range.clone());
        check("next", json!(next.map(|found| hit(found, raw))));
        let previous = bound.find_previous(0..0).unwrap();
        check("previous", json!(previous.map(|found| hit(found, raw))));
        check(
            "replaceAll",
            json!(search::replace_all(&state).map(|tx| snapshot(state.clone(), tx))),
        );
        if let Some(first) = first {
            state
                .update(
                    Transaction::default()
                        .with_selection(EditorSelection::single(first.start, first.end)),
                )
                .unwrap();
            let replacement = search::replace_next(&state).map(|tx| snapshot(state, tx));
            check("replaceNext", json!(replacement));
        }
    }
}
