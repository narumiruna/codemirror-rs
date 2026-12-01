//! Replay capture slots in regular expressions against pinned @codemirror/search 6.7.3.

use codemirror_rs::{
    EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    line_projection::editor_line_extension,
    search::{self, SearchMatch, SearchOptions, SearchQuery},
};
use serde_json::{Value, json};

fn capture(hit: SearchMatch<'_>, source: &str) -> Value {
    assert!(hit.precise);
    assert_eq!(hit.captures[0], Some(&source[hit.range.clone()]));
    assert_eq!(hit.text, &source[hit.range.clone()]);
    let mut result = vec![json!(hit.range.start), json!(hit.range.end)];
    result.extend(hit.captures.into_iter().map(|capture| json!(capture)));
    json!(result)
}

#[test]
fn capture_slots_match_the_pinned_cursor_navigation_and_replacement() {
    for row in include_str!("fixtures/search_regexp_repeated_captures.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "search")
    {
        let id = row["id"].as_str().unwrap();
        let raw = row["raw"].as_str().unwrap();
        let options = SearchOptions {
            regexp: true,
            ..SearchOptions::default()
        };
        let separator = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |separator| {
                LINE_SEPARATOR.of(separator.into())
            });
        let mut state = EditorState::with_extensions(
            raw,
            Extension::group([
                editor_line_extension(),
                search::extension(options),
                separator,
            ]),
        )
        .unwrap();
        let query = SearchQuery::new(row["pattern"].as_str().unwrap(), options)
            .unwrap()
            .with_replacement(row["replace"].as_str().unwrap());
        let bound = query.in_state(&state);
        let matches: Vec<_> = bound
            .cursor(0..raw.len())
            .unwrap()
            .map(|hit| capture(hit, raw))
            .collect();
        assert_eq!(json!(matches), row["matches"], "cursor: {id}");
        assert_eq!(
            capture(bound.find_next(0..0).unwrap().unwrap(), raw),
            row["next"],
            "next: {id}"
        );
        assert_eq!(
            capture(bound.find_previous(0..0).unwrap().unwrap(), raw),
            row["previous"],
            "wrap previous: {id}"
        );

        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let replacement = search::replace_all(&state).unwrap();
        let changes: Vec<_> = replacement
            .changes()
            .changes()
            .map(|(range, insert)| json!([range.start, range.end, insert]))
            .collect();
        assert_eq!(json!(changes), row["changes"], "changes: {id}");
        state.update(replacement).unwrap();
        assert_eq!(
            state.text().as_str(),
            row["after"].as_str().unwrap(),
            "after: {id}"
        );
    }
}

#[test]
fn zero_count_capture_replacement_keeps_raw_crlf_in_text_only_search() {
    let raw = "🦀a\r\nβ\ra\r\n";
    let mut text = Text::new(raw);
    let query = SearchQuery::new(
        r"(a\r\n)(?<skipped>é){0}",
        SearchOptions {
            regexp: true,
            ..SearchOptions::default()
        },
    )
    .unwrap();
    let first = query.cursor(&text, 0..text.len()).unwrap().next().unwrap();
    assert_eq!(first.range, 4..7);
    assert_eq!(first.captures, [Some("a\r\n"), Some("a\r\n"), None]);
    let changes = query.replace_all(&text, "<$1:$2>").unwrap();
    let inverse = changes.inverted(&text).unwrap();
    changes.apply_to(&mut text).unwrap();
    assert_eq!(text.as_str(), "🦀<a\r\n:undefined>β\r<a\r\n:undefined>");
    inverse.apply_to(&mut text).unwrap();
    assert_eq!(text.as_str(), raw);
}
