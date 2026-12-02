use codemirror_rs::{
    EditError,
    utf16::{
        ChangeSet, EditorSelection, EditorState, History, Text,
        search::{SearchCursor, replace_all},
    },
};
use serde_json::{Value, json};

fn rows(kind: &'static str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_utf16_literal.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn wire(changes: &ChangeSet) -> Vec<Value> {
    changes
        .sections()
        .map(|(size, insert)| match insert {
            None => json!(size),
            Some(insert) => {
                let mut part = vec![json!(size)];
                if !insert.is_empty() {
                    part.extend(insert.to_lines().into_iter().map(|line| json!(line)));
                }
                json!(part)
            }
        })
        .collect()
}

#[test]
fn literal_cursor_matches_pinned_unit_ranges_and_precision() {
    for row in rows("cursor") {
        let name = row["name"].as_str().unwrap();
        let input = text(&row["lines"]);
        let query: Vec<u16> = serde_json::from_value(row["query"].clone()).unwrap();
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let hits: Vec<_> = SearchCursor::in_range(&input, &query, from..to)
            .unwrap()
            .map(|hit| (hit.range.start, hit.range.end, hit.precise))
            .collect();
        assert_eq!(json!(hits), row["matches"], "{name}");
    }
}

#[test]
fn a_storage_leaf_edge_does_not_split_a_pair() {
    let high = 0xd83d;
    let low = 0xde00;
    // State places offset 1024 in the second storage leaf of this line.
    let mut line = vec![u16::from(b'x'); 1023];
    line.extend([high, low, high]);
    let input = Text::from_lines(&[&line]).unwrap();

    let hits: Vec<_> = SearchCursor::new(&input, &[high])
        .map(|hit| (hit.range, hit.precise))
        .collect();
    assert_eq!(hits, [(1023..1025, false), (1025..1026, true)]);
    let hit = SearchCursor::in_range(&input, &[high], 1023..1024)
        .unwrap()
        .next()
        .unwrap();
    assert_eq!((hit.range, hit.precise), (1023..1024, true));
    let hit = SearchCursor::new(&input, &[low, high]).next().unwrap();
    assert_eq!((hit.range, hit.precise), (1024..1026, true));
}

#[test]
fn first_hit_in_a_large_shared_line_does_not_materialize_the_window() {
    let query = [u16::from(b'x')];
    let mut input = Text::from_lines(&[&query]).unwrap();
    // Doubling shares the tree, so this line is much larger than its storage.
    for _ in 0..usize::BITS - 4 {
        input = input.append(&input).unwrap();
    }
    let start = input.len() / 2 + 1;
    let mut full = SearchCursor::new(&input, &query);
    let mut clipped = SearchCursor::in_range(&input, &query, start..input.len() - 1).unwrap();
    drop(input); // Cursors own the text snapshot and only borrow the query.
    assert_eq!(full.next().unwrap().range, 0..1);
    assert_eq!(clipped.next().unwrap().range, start..start + 1);
}

#[test]
fn replace_all_matches_pinned_edits_and_retains_lossless_text() {
    for row in rows("replace") {
        let name = row["name"].as_str().unwrap();
        let input = text(&row["lines"]);
        let query: Vec<u16> = serde_json::from_value(row["query"].clone()).unwrap();
        let insert = text(&row["insert"]);
        let plan = replace_all(&input, &query, &insert).unwrap();
        assert_eq!(plan.length(), input.len(), "{name}");
        assert_eq!(json!(wire(&plan)), row["wire"], "{name}");
        let expected = text(&row["result"]);
        assert_eq!(plan.apply(&input).unwrap(), expected, "{name}");
        let state = EditorState::new(input.clone(), EditorSelection::single(0, 0)).unwrap();
        let mut history = History::new(state);
        history.update(&plan, None, true).unwrap();
        assert_eq!(history.state().text(), &expected, "{name}: state");
        if !plan.is_empty() {
            assert!(history.undo().unwrap().is_some());
            assert_eq!(history.state().text(), &input, "{name}: undo");
            assert!(history.redo().unwrap().is_some());
            assert_eq!(history.state().text(), &expected, "{name}: redo");
        }
    }
}

#[test]
fn empty_queries_and_windows_do_not_match_and_invalid_ranges_are_rejected() {
    let input = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    assert!(SearchCursor::new(&input, &[]).next().is_none());
    let plan = replace_all(&input, &[], &Text::default()).unwrap();
    assert!(plan.is_empty());
    assert_eq!(plan.length(), input.len());
    assert!(
        SearchCursor::in_range(&input, &[0xde00], 1..1)
            .unwrap()
            .next()
            .is_none()
    );
    let reversed = std::ops::Range { start: 2, end: 1 };
    for range in [reversed, 1..3] {
        assert!(matches!(
            SearchCursor::in_range(&input, &[], range),
            Err(EditError::InvalidRange)
        ));
    }
}
