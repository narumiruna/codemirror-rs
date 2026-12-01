use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    search::{self, SearchCursor, SearchOptions, SearchPanelInput, SearchQuery},
    view::Viewport,
};
use serde_json::{Value, json};

fn rows(kind: &'static str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_explicit_literal_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

type Visits = Arc<Mutex<Vec<[usize; 2]>>>;

fn example(row: &Value) -> (EditorState, SearchQuery, Visits) {
    let options = SearchOptions {
        whole_word: row["wholeWord"] == true,
        ..SearchOptions::default()
    };
    let state = EditorState::create(
        row["source"].as_str().unwrap(),
        None,
        Extension::group([
            LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()),
            search::extension(options),
        ]),
    )
    .unwrap();
    assert_eq!(state.text().as_str(), row["raw"]);
    let visits = Visits::default();
    let track = visits.clone();
    let reject = serde_json::from_value::<Option<usize>>(row["reject"].clone()).unwrap();
    let query = SearchQuery::new(row["pattern"].as_str().unwrap(), options)
        .unwrap()
        .with_replacement(row["replacement"].as_str().unwrap_or_default())
        .with_test(move |found, state| {
            let range = &found.range;
            assert_eq!(found.text, &state.text().as_str()[range.clone()]);
            track.lock().unwrap().push([range.start, range.end]);
            reject != Some(range.start)
        });
    (state, query, visits)
}

#[test]
fn explicit_separator_literal_cursor_uses_logical_breaks_with_original_ranges() {
    for row in rows("cursor") {
        let id = row["id"].as_str().unwrap();
        let (state, query, visits) = example(&row);
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let matches: Vec<_> = query
            .in_state(&state)
            .cursor(from..to)
            .unwrap()
            .map(|hit| json!([hit.range.start, hit.range.end, hit.precise]))
            .collect();
        assert_eq!(json!(matches), row["matches"], "{id}");
        assert_eq!(json!(*visits.lock().unwrap()), row["visits"], "{id}");
    }
}

#[test]
fn explicit_separator_literal_navigation_and_replacement_use_logical_breaks() {
    for row in rows("command") {
        let id = row["id"].as_str().unwrap();
        let (mut state, query, visits) = example(&row);
        let at = serde_json::from_value(row["at"].clone()).unwrap();
        state
            .update(
                Transaction::default()
                    .with_selection(EditorSelection::single(at, at))
                    .with_effects([search::set_search_query(query)]),
            )
            .unwrap();
        let update = match row["action"].as_str().unwrap() {
            "findNext" => search::find_next(&state),
            "findPrevious" => search::find_previous(&state),
            "replaceAll" => search::replace_all(&state),
            action => panic!("unknown action: {action}"),
        }
        .unwrap_or_else(|| panic!("no transaction: {id}"));
        state.update(update).unwrap();
        let selected = state.selection().main();
        assert_eq!(
            json!([selected.anchor(), selected.head()]),
            row["selected"],
            "{id}"
        );
        assert_eq!(state.text().as_str(), row["result"], "{id}");
        assert_eq!(json!(*visits.lock().unwrap()), row["visits"], "{id}");
    }
}

#[test]
fn explicit_separator_literal_highlight_merges_visible_ranges_by_logical_gap() {
    for row in rows("highlight") {
        let id = row["id"].as_str().unwrap();
        let (mut state, query, visits) = example(&row);
        let open = search::open_search_panel(&state, SearchPanelInput::Missing).unwrap();
        state.update(open).unwrap();
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let ranges: Vec<[usize; 2]> = serde_json::from_value(row["ranges"].clone()).unwrap();
        let viewport =
            Viewport::around(state.text(), ranges.into_iter().map(|[a, b]| a..b)).unwrap();
        let marks = search::highlight_search_matches(&state, &viewport).unwrap();
        let matches: Vec<_> = marks
            .iter(0)
            .map(|mark| json!([mark.from, mark.to, mark.value.class()]))
            .collect();
        assert_eq!(json!(matches), row["matches"], "{id}");
        assert_eq!(json!(*visits.lock().unwrap()), row["visits"], "{id}");
    }
}

#[test]
fn text_only_and_split_crlf_literal_cursors_remain_raw() {
    let raw = "🦀A\r\nβ";
    let separator = LINE_SEPARATOR.of("::".into());
    let parsed = EditorState::create("🦀A\r::β", None, separator.clone()).unwrap();
    let native = EditorState::create_from_text(Text::new(raw), None, separator).unwrap();
    let text = native.text();
    let query = SearchQuery::new(r"\nβ", SearchOptions::default()).unwrap();
    let scan = 0..raw.len();
    assert_eq!(parsed.text().as_str(), raw);
    let bound = query.in_state(&native);
    let projected = bound.cursor(scan.clone()).unwrap().next().unwrap();
    assert_eq!(projected.range, 5..9);
    assert_eq!(projected.text, "\r\nβ");
    for hit in [
        SearchCursor::new(text, "\nβ").next(),
        query.cursor(text, scan.clone()).unwrap().next(),
        bound.cursor(6..raw.len()).unwrap().next(),
        query.in_state(&parsed).cursor(scan).unwrap().next(),
    ] {
        let hit = hit.unwrap();
        assert_eq!(hit.range, 6..9);
        assert_eq!(hit.text, "\nβ");
    }
}
