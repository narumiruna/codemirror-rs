use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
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
                json!([hit.range.start, hit.range.end, hit.captures])
            })
            .collect();
        assert_eq!(json!(matches), row["matches"], "{id}");
    }
}

#[test]
fn direct_and_split_crlf_cursors_keep_native_input() {
    let raw = "🦀A\r\nβ";
    let separator = LINE_SEPARATOR.of("::".into());
    let parsed = EditorState::create("🦀A\r::β", None, separator.clone()).unwrap();
    let native = EditorState::create_from_text(Text::new(raw), None, separator).unwrap();
    let query = SearchQuery::new(
        r"\nβ",
        SearchOptions {
            regexp: true,
            ..SearchOptions::default()
        },
    )
    .unwrap();
    let text = native.text();
    assert_eq!(parsed.text().as_str(), raw);
    let scan = 0..raw.len();
    let hit = query
        .in_state(&native)
        .cursor(scan.clone())
        .unwrap()
        .next()
        .unwrap();
    assert_eq!(hit.range, 5..9);
    assert_eq!(hit.captures, [Some("\r\nβ")]);
    for hit in [
        RegExpCursor::in_range(text, query.search(), scan.clone(), CursorOptions::default())
            .unwrap()
            .next(),
        query.cursor(text, scan.clone()).unwrap().next(),
        query.in_state(&native).cursor(6..raw.len()).unwrap().next(), // Split raw CRLF.
        query.in_state(&parsed).cursor(scan).unwrap().next(),
    ] {
        let hit = hit.unwrap();
        assert_eq!(hit.range, 6..9);
        assert_eq!(hit.captures, [Some("\nβ")]);
    }
}

#[test]
fn search_distinguishes_raw_crlf_from_content_cr_next_to_a_stored_break() {
    let mut state = EditorState::create("A\r::B", None, LINE_SEPARATOR.of("::".into())).unwrap();
    let end = state.text().len();
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(end..end, " / A\r\nB")).unwrap(),
        ))
        .unwrap();
    assert_eq!(state.text().as_str(), "A\r\nB / A\r\nB");
    let options = SearchOptions {
        regexp: true,
        ..SearchOptions::default()
    };
    for (pattern, range, capture) in [(r"A(\r)\nB", 0..4, "\r"), (r"A(\n)B", 7..11, "\r\n")] {
        let query = SearchQuery::new(pattern, options).unwrap();
        let mut matches = query
            .in_state(&state)
            .cursor(0..state.text().len())
            .unwrap();
        let hit = matches.next().unwrap();
        assert_eq!(hit.range, range);
        assert_eq!(hit.captures[1], Some(capture));
        assert!(matches.next().is_none());
    }
}
