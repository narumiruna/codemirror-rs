use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditorState, Text, Transaction,
    search::{self, CursorOptions, RegExpCursor, SearchOptions, SearchQuery},
    view::ANNOUNCE,
};
use serde_json::{Value, json};

fn rows(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_regexp_line_modifiers.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn options(case_sensitive: bool) -> SearchOptions {
    SearchOptions {
        regexp: true,
        case_sensitive,
        ..SearchOptions::default()
    }
}

#[test]
fn scoped_line_modifiers_match_the_pinned_cursor_and_query() {
    for row in rows("cursor") {
        let id = row["id"].as_str().unwrap();
        let pattern = row["pattern"].as_str().unwrap();
        let text = Text::new(row["doc"].as_str().unwrap());
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let ignore_case = row["ignoreCase"].as_bool().unwrap();
        let reject_text = row["rejectText"].as_str().map(str::to_owned);
        let visits = Arc::new(Mutex::new(Vec::new()));
        let log = visits.clone();
        let query = SearchQuery::new(pattern, options(!ignore_case))
            .unwrap_or_else(|error| panic!("{id}: {error}"))
            .with_test(move |hit, _| {
                log.lock().unwrap().push([hit.range.start, hit.range.end]);
                Some(hit.text) != reject_text.as_deref()
            });
        let hits = |hit: search::SearchMatch<'_>| {
            assert!(hit.precise, "{id}");
            assert_eq!(hit.text, &text.as_str()[hit.range.clone()], "{id}");
            let mut row = vec![json!(hit.range.start), json!(hit.range.end)];
            row.extend(hit.captures.into_iter().map(|capture| json!(capture)));
            row
        };
        let actual: Vec<_> = query.cursor(&text, from..to).unwrap().map(hits).collect();
        assert_eq!(json!(actual), row["matches"], "{id}");
        assert_eq!(json!(*visits.lock().unwrap()), row["visits"], "{id}");
        let direct: Vec<_> = RegExpCursor::in_range(
            &text,
            pattern,
            from..to,
            CursorOptions {
                ignore_case,
                ..CursorOptions::default()
            },
        )
        .unwrap()
        .map(|hit| [hit.range.start, hit.range.end])
        .collect();
        assert_eq!(json!(direct), row["visits"], "{id}");
    }
}

#[test]
fn invalid_modifier_groups_are_rejected_but_static_limits_use_fallback() {
    for row in rows("invalid").chain(rows("nativeBound")) {
        for pattern in row["patterns"].as_array().unwrap() {
            let pattern = pattern.as_str().unwrap();
            assert!(
                SearchQuery::from_input(pattern, options(true)).is_valid()
                    == (row["kind"] == "nativeBound"),
                "{pattern}"
            );
        }
    }
}

#[test]
fn scoped_captures_flow_into_replace_all() {
    for row in rows("replaceAll") {
        let options = options(false);
        let query = SearchQuery::new(row["pattern"].as_str().unwrap(), options)
            .unwrap()
            .with_replacement(row["replacement"].as_str().unwrap());
        let mut state =
            EditorState::with_extensions(row["doc"].as_str().unwrap(), search::extension(options))
                .unwrap();
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let tx = search::replace_all(&state).unwrap();
        let changes: Vec<_> = tx
            .changes()
            .changes()
            .map(|(range, text)| json!([range.start, range.end, text]))
            .collect();
        let announce: Vec<_> = tx
            .effects()
            .iter()
            .filter_map(|effect| effect.get(&ANNOUNCE))
            .collect();
        assert_eq!(json!(changes), row["changes"]);
        assert_eq!(json!(announce), row["announce"]);
        assert_eq!(json!(tx.user_event()), row["event"]);
        state.update(tx).unwrap();
        assert_eq!(json!(state.text().as_str()), row["after"]);
    }
}
