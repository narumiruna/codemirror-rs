use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Transaction,
    search::{self, CursorOptions, RegExpCursor, SearchOptions, SearchQuery},
    view::{ANNOUNCE, SCROLL_INTO_VIEW},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_explicit_regexp_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "command")
}

fn example(row: &Value) -> (EditorState, SearchQuery) {
    let options = SearchOptions {
        regexp: true,
        case_sensitive: true,
        ..SearchOptions::default()
    };
    let [anchor, head]: [usize; 2] = serde_json::from_value(row["before"].clone()).unwrap();
    let mut state = EditorState::create(
        row["source"].as_str().unwrap(),
        Some(EditorSelection::single(anchor, head)),
        Extension::group([
            LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()),
            search::extension(options),
        ]),
    )
    .unwrap();
    assert_eq!(state.text().as_str(), row["raw"]);
    let query = SearchQuery::new(row["pattern"].as_str().unwrap(), options)
        .unwrap()
        .with_replacement(row["replace"].as_str().unwrap());
    state
        .update(Transaction::default().with_effects([search::set_search_query(query.clone())]))
        .unwrap();
    (state, query)
}

#[test]
fn explicit_separator_commands_use_logical_matches_and_replacements() {
    for row in rows() {
        let id = row["id"].as_str().unwrap();
        let (mut state, _) = example(&row);
        let tx = match row["action"].as_str().unwrap() {
            "findNext" => search::find_next(&state),
            "findPrevious" => search::find_previous(&state),
            "replaceAll" => search::replace_all(&state),
            "replaceNext" => search::replace_next(&state),
            action => panic!("unknown action {action}"),
        };
        let result = tx.map(|tx| {
            let changes: Vec<_> = tx.changes().changes().map(|(range, insert)| {
                json!([range.start, range.end, insert])
            }).collect();
            let announce: Vec<_> = tx.effects().iter().filter_map(|effect| effect.get(&ANNOUNCE)).cloned().collect();
            let scroll: Vec<_> = tx.effects().iter().filter_map(|effect| effect.get(&SCROLL_INTO_VIEW))
                .map(|target| [target.range.anchor(), target.range.head()]).collect();
            let event = tx.user_event().map(str::to_owned);
            state.update(tx).unwrap();
            let range = state.selection().main();
            json!({"changes": changes, "raw": state.text().as_str(), "selection": [range.anchor(), range.head()],
                "announce": announce, "scroll": scroll, "event": event})
        });
        assert_eq!(json!(result), row["result"], "{id}");
    }
}

#[test]
fn explicit_separator_cursor_keeps_original_bytes() {
    for row in rows() {
        let id = row["id"].as_str().unwrap();
        let (state, query) = example(&row);
        let raw = state.text().as_str();
        let matches: Vec<_> = query
            .in_state(&state)
            .cursor(0..raw.len())
            .unwrap()
            .map(|hit| {
                assert_eq!(hit.text, &raw[hit.range.clone()], "{id}");
                let captures: Vec<_> = hit
                    .captures
                    .into_iter()
                    .map(|capture| capture.map(|capture| capture.replace("\r\n", "\n")))
                    .collect();
                json!([hit.range.start, hit.range.end, captures])
            })
            .collect();
        assert_eq!(json!(matches), row["matches"], "{id}");
    }
}

#[test]
fn direct_and_split_crlf_cursors_keep_native_input() {
    let raw = "🦀A\r\r\nβ";
    let state = EditorState::create("🦀A\r::β", None, LINE_SEPARATOR.of("::".into())).unwrap();
    let query = SearchQuery::new(
        r"\nβ",
        SearchOptions {
            regexp: true,
            ..SearchOptions::default()
        },
    )
    .unwrap();
    let text = state.text();
    assert_eq!(text.as_str(), raw);
    let scan = 0..raw.len();
    let hit = query
        .in_state(&state)
        .cursor(scan.clone())
        .unwrap()
        .next()
        .unwrap();
    assert_eq!(hit.range, 6..10);
    assert_eq!(hit.captures, [Some("\r\nβ")]);
    for hit in [
        RegExpCursor::in_range(text, query.search(), scan.clone(), CursorOptions::default())
            .unwrap()
            .next(),
        query.cursor(text, scan).unwrap().next(),
        query.in_state(&state).cursor(7..raw.len()).unwrap().next(), // Start between CR and LF.
    ] {
        let hit = hit.unwrap();
        assert_eq!(hit.range, 7..10);
        assert_eq!(hit.captures, [Some("\nβ")]);
    }
}
