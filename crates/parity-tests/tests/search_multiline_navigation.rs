//! Replay the pinned Search 6.7.3 commands against original UTF-8 source bytes.

use std::sync::{Arc, Mutex};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    Transaction,
    language::line_projection::editor_line_extension,
    search::{self, RegExpCursor, SearchCursor, SearchOptions, SearchPanelInput, SearchQuery},
    view::{ANNOUNCE, SCROLL_INTO_VIEW, Viewport},
};
use serde_json::{Value, json};

fn source(row: &Value) -> String {
    row["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| match part.as_str() {
            Some(text) => text.to_owned(),
            None => part[0]
                .as_str()
                .unwrap()
                .repeat(serde_json::from_value(part[1].clone()).unwrap()),
        })
        .collect()
}

fn selection(selection: &EditorSelection) -> Vec<[usize; 2]> {
    selection
        .ranges()
        .iter()
        .map(|range| [range.anchor(), range.head()])
        .collect()
}

#[test]
fn commands_match_the_pinned_logical_line_search() {
    for line in include_str!("fixtures/search_multiline_navigation.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["kind"] != "command" {
            continue;
        }
        let id = row["id"].as_str().unwrap();
        let raw = source(&row);
        let options = SearchOptions {
            regexp: row["regexp"] != false,
            literal: row["literal"] == true,
            ..SearchOptions::default()
        };
        let [anchor, head]: [usize; 2] = serde_json::from_value(row["before"].clone()).unwrap();
        let separator = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |separator| {
                LINE_SEPARATOR.of(separator.into())
            });
        let mut state = EditorState::with_extensions(
            raw.as_str(),
            Extension::group([
                search::extension(options),
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                editor_line_extension(),
                separator,
            ]),
        )
        .unwrap();
        let visits = Arc::new(Mutex::new(Vec::new()));
        let visits_for_test = visits.clone();
        let expected_source = raw.clone();
        let query = SearchQuery::new(row["pattern"].as_str().unwrap(), options)
            .unwrap()
            .with_replacement(row["replace"].as_str().unwrap())
            .with_test(move |hit, state| {
                assert_eq!(state.text().as_str(), expected_source);
                assert_eq!(hit.text, &expected_source[hit.range.clone()]);
                visits_for_test
                    .lock()
                    .unwrap()
                    .push([hit.range.start, hit.range.end]);
                true
            });
        state
            .update(
                Transaction::default()
                    .with_selection(EditorSelection::single(anchor, head))
                    .with_effects([search::set_search_query(query)]),
            )
            .unwrap();
        let result = match row["action"].as_str().unwrap() {
            "findNext" => search::find_next(&state),
            "findPrevious" => search::find_previous(&state),
            "selectMatches" => search::select_matches(&state),
            "replaceNext" => search::replace_next(&state),
            "replaceAll" => search::replace_all(&state),
            other => panic!("unknown command {other}"),
        };
        assert_eq!(json!(*visits.lock().unwrap()), row["visits"], "{id}");
        assert_eq!(result.is_some(), !row["result"].is_null(), "{id}");
        let result = result.map(|tx| {
            let selected = tx.selection().map(selection);
            let changes: Vec<_> = tx
                .changes()
                .changes()
                .map(|(range, insert)| json!([range.start, range.end, insert]))
                .collect();
            let announce: Vec<_> = tx.effects().iter().filter_map(|e| e.get(&ANNOUNCE)).cloned().collect();
            let scroll: Vec<_> = tx
                .effects()
                .iter()
                .filter_map(|e| e.get(&SCROLL_INTO_VIEW))
                .map(|target| [target.range.anchor(), target.range.head()])
                .collect();
            let event = tx.user_event().map(str::to_owned);
            let expected_changes: Vec<(usize, usize, String)> =
                serde_json::from_value(row["result"]["changes"].clone()).unwrap();
            let mut after = raw.clone();
            for (from, to, insert) in expected_changes.into_iter().rev() {
                after.replace_range(from..to, &insert);
            }
            state.update(tx).unwrap();
            assert_eq!(state.text().as_str(), after, "{id}");
            json!({"changes": changes, "selected": selected, "selection": selection(state.selection()),
                "announce": announce, "scroll": scroll, "event": event})
        });
        assert_eq!(json!(result), row["result"], "{id}");
    }
}

#[test]
fn linewise_query_respects_pinned_cursor_bounds_and_captures() {
    for line in include_str!("fixtures/search_multiline_navigation.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["kind"] != "cursor" {
            continue;
        }
        let id = row["id"].as_str().unwrap();
        let raw = row["raw"].as_str().unwrap();
        let state = EditorState::with_extensions(raw, editor_line_extension()).unwrap();
        let visits = Arc::new(Mutex::new(Vec::new()));
        let log = visits.clone();
        let reject = row["reject"].as_str().map(str::to_owned);
        let query = SearchQuery::new(
            row["pattern"].as_str().unwrap(),
            SearchOptions {
                regexp: true,
                ..SearchOptions::default()
            },
        )
        .unwrap()
        .with_test(move |hit, _| {
            log.lock().unwrap().push([hit.range.start, hit.range.end]);
            Some(hit.text) != reject.as_deref()
        });
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let matches: Vec<_> = query
            .in_state(&state)
            .cursor(from..to)
            .unwrap()
            .map(|hit| {
                assert_eq!(hit.text, &raw[hit.range.clone()], "{id}");
                assert!(hit.precise, "{id}");
                let mut matched = vec![json!(hit.range.start), json!(hit.range.end)];
                matched.extend(hit.captures.into_iter().map(|capture| json!(capture)));
                matched
            })
            .collect();
        assert_eq!(json!(matches), row["matches"], "{id}");
        assert_eq!(json!(*visits.lock().unwrap()), row["visits"], "{id}");
    }
}

#[test]
fn literal_queries_match_pinned_cursor_ranges_and_filter_order() {
    for row in include_str!("fixtures/search_multiline_navigation.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "literalCursor")
    {
        let id = row["id"].as_str().unwrap();
        let raw = row["raw"].as_str().unwrap();
        let state = EditorState::with_extensions(raw, editor_line_extension()).unwrap();
        let visits = Arc::new(Mutex::new(Vec::new()));
        let log = visits.clone();
        let rejected = row["rejected"].as_u64().map(|at| at as usize);
        let query = SearchQuery::new(
            row["pattern"].as_str().unwrap(),
            SearchOptions {
                whole_word: row["wholeWord"] == true,
                ..SearchOptions::default()
            },
        )
        .unwrap()
        .with_test(move |hit, state| {
            assert_eq!(hit.text, &state.text().as_str()[hit.range.clone()]);
            log.lock().unwrap().push([hit.range.start, hit.range.end]);
            Some(hit.range.start) != rejected
        });
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let matches: Vec<_> = query
            .in_state(&state)
            .cursor(from..to)
            .unwrap()
            .map(|hit| {
                assert_eq!(hit.text, &raw[hit.range.clone()], "{id}");
                assert!(hit.captures.is_empty(), "{id}");
                json!([hit.range.start, hit.range.end, hit.precise])
            })
            .collect();
        assert_eq!(json!(matches), row["matches"], "{id}");
        assert_eq!(json!(*visits.lock().unwrap()), row["visits"], "{id}");
    }
}

#[test]
fn literal_highlight_uses_pinned_logical_margins() {
    for row in include_str!("fixtures/search_multiline_navigation.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "literalHighlight")
    {
        let id = row["id"].as_str().unwrap();
        let raw = source(&row);
        let selected: Option<[usize; 2]> = serde_json::from_value(row["selected"].clone()).unwrap();
        let mut state = EditorState::create_from_text(
            Text::new(raw),
            selected.map(|[anchor, head]| EditorSelection::single(anchor, head)),
            Extension::group([
                editor_line_extension(),
                search::extension(SearchOptions::default()),
            ]),
        )
        .unwrap();
        let query =
            SearchQuery::new(row["pattern"].as_str().unwrap(), SearchOptions::default()).unwrap();
        state
            .update(search::open_search_panel(&state, SearchPanelInput::Missing).unwrap())
            .unwrap();
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let bounds: Vec<[usize; 2]> = serde_json::from_value(row["ranges"].clone()).unwrap();
        let viewport =
            Viewport::around(state.text(), bounds.into_iter().map(|[from, to]| from..to)).unwrap();
        let marks = search::highlight_search_matches(&state, &viewport).unwrap();
        let ranges: Vec<_> = marks
            .iter(0)
            .map(|mark| json!([mark.from, mark.to, mark.value.class()]))
            .collect();
        assert_eq!(json!(ranges), row["matches"], "{id}");
    }
}

#[test]
fn literal_raw_paths_still_match_original_bytes() {
    let raw = "🦀A\r\nβ / A\rβ / A\nβ";
    let projected = EditorState::with_extensions(raw, editor_line_extension()).unwrap();
    let bare = EditorState::new(raw);
    let query = SearchQuery::new(r"\nβ", SearchOptions::default()).unwrap();
    let ranges =
        |cursor: search::SearchMatches<'_>| cursor.map(|hit| hit.range).collect::<Vec<_>>();
    let native = [6..9, 20..23];
    assert_eq!(
        ranges(query.cursor(projected.text(), 0..raw.len()).unwrap()),
        native
    );
    assert_eq!(
        ranges(query.in_state(&bare).cursor(0..raw.len()).unwrap()),
        native
    );
    assert_eq!(
        ranges(query.in_state(&projected).cursor(6..raw.len()).unwrap()),
        native
    );
    assert_eq!(
        SearchCursor::new(projected.text(), "\nβ")
            .map(|hit| hit.range)
            .collect::<Vec<_>>(),
        native
    );
    assert_eq!(
        ranges(query.in_state(&projected).cursor(0..raw.len()).unwrap()),
        [5..9, 13..16, 20..23]
    );
}

#[test]
fn linewise_raw_cursors_and_split_crlf_ranges_retain_source_bytes() {
    let raw = "🦀 A\rβ A\r\nβ";
    let state = EditorState::with_extensions(raw, editor_line_extension()).unwrap();
    let bare = EditorState::new(raw);
    let pattern = "A(?s:(.))β";
    let query = SearchQuery::new(
        pattern,
        SearchOptions {
            regexp: true,
            ..SearchOptions::default()
        },
    )
    .unwrap();
    assert!(
        query
            .in_state(&state)
            .cursor(5..raw.len())
            .unwrap()
            .next()
            .is_none()
    );
    for hit in [
        RegExpCursor::new(state.text(), pattern).unwrap().next(),
        query.cursor(state.text(), 5..raw.len()).unwrap().next(),
        query.in_state(&bare).cursor(5..raw.len()).unwrap().next(),
        query.in_state(&state).cursor(5..12).unwrap().next(), // End inside CRLF.
    ] {
        let hit = hit.unwrap();
        assert_eq!(hit.range, 5..9);
        assert_eq!(hit.captures, [Some("A\rβ"), Some("\r")]);
    }
}

#[test]
fn projection_returns_source_captures_and_keeps_raw_cursor_paths() {
    let raw = "🦀 A\r\nβ A\rβ";
    let state = EditorState::with_extensions(raw, editor_line_extension()).unwrap();
    let query = SearchQuery::new(
        r"A(\n)β",
        SearchOptions {
            regexp: true,
            ..SearchOptions::default()
        },
    )
    .unwrap();
    let found: Vec<_> = query
        .in_state(&state)
        .cursor(5..raw.len())
        .unwrap()
        .collect();
    assert_eq!(found[0].range, 5..10);
    assert_eq!(found[0].captures, [Some("A\r\nβ"), Some("\r\n")]);
    assert_eq!(found[1].range, 11..15);
    assert_eq!(found[1].captures, [Some("A\rβ"), Some("\r")]);
    assert_eq!(found.len(), 2);
    assert!(
        query
            .cursor(state.text(), 0..raw.len())
            .unwrap()
            .next()
            .is_none()
    );
    assert!(
        query
            .in_state(&EditorState::new(raw))
            .cursor(0..raw.len())
            .unwrap()
            .next()
            .is_none()
    );
    assert!(query.in_state(&state).cursor(5..9).is_err()); // Inside beta.
    assert!(
        query
            .in_state(&state)
            .cursor(5..8)
            .unwrap()
            .next()
            .is_none()
    ); // Truncated before beta.

    let query = SearchQuery::new(r"\nβ", query.options()).unwrap();
    // This native range starts on the LF byte, so retain raw matching for this scan.
    assert_eq!(
        query
            .in_state(&state)
            .cursor(7..10)
            .unwrap()
            .next()
            .unwrap()
            .range,
        7..10
    );
    let raw_match = RegExpCursor::new(state.text(), r"A(\r\n)β")
        .unwrap()
        .next()
        .unwrap();
    assert_eq!(raw_match.range, 5..10);
    assert_eq!(raw_match.captures[1], Some("\r\n"));
}
