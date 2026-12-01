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
