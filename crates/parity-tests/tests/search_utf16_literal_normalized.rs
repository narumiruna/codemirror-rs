use codemirror_rs::{
    EditError,
    utf16::{
        ChangeSet, Text,
        search::{SearchCursor, replace_all_normalized},
    },
};
use serde_json::{Value, json};

fn rows(kind: &'static str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_utf16_literal_normalized.jsonl")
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
fn normalized_cursor_matches_pinned_unit_ranges_and_precision() {
    for row in rows("cursor") {
        let name = row["name"].as_str().unwrap();
        let input = text(&row["lines"]);
        let query: Vec<u16> = serde_json::from_value(row["query"].clone()).unwrap();
        let ignore_case = row["ignoreCase"].as_bool().unwrap();
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let hits: Vec<_> = SearchCursor::in_range_normalized(&input, &query, from..to, ignore_case)
            .unwrap()
            .map(|hit| (hit.range.start, hit.range.end, hit.precise))
            .collect();
        assert_eq!(json!(hits), row["matches"], "{name}");
    }
}

#[test]
fn normalized_replace_all_matches_pinned_edits() {
    for row in rows("replace") {
        let name = row["name"].as_str().unwrap();
        let input = text(&row["lines"]);
        let query: Vec<u16> = serde_json::from_value(row["query"].clone()).unwrap();
        let ignore_case = row["ignoreCase"].as_bool().unwrap();
        let insert = text(&row["insert"]);
        let plan = replace_all_normalized(&input, &query, &insert, ignore_case).unwrap();
        assert_eq!(plan.length(), input.len(), "{name}");
        assert_eq!(json!(wire(&plan)), row["wire"], "{name}");
        assert_eq!(plan.apply(&input).unwrap(), text(&row["result"]), "{name}");
    }
}

#[test]
fn storage_leaf_edge_does_not_split_a_scalar_for_normalization() {
    let mut line = vec![u16::from(b'x'); 1023];
    // State places offset 1024 in the second storage leaf of this line.
    line.extend([0xd835, 0xdc00]); // Mathematical bold capital A.
    let input = Text::from_lines(&[&line]).unwrap();
    let hit = SearchCursor::new_normalized(&input, &[u16::from(b'A')], false)
        .next()
        .unwrap();
    assert_eq!((hit.range, hit.precise), (1023..1025, true));
    assert!(
        SearchCursor::new(&input, &[u16::from(b'A')])
            .next()
            .is_none()
    );
}

#[test]
fn normalized_first_hit_does_not_materialize_a_large_shared_window() {
    let mut input = Text::from_lines(&[&[0xd835, 0xdc00]]).unwrap();
    for _ in 0..usize::BITS - 4 {
        input = input.append(&input).unwrap();
    }
    let start = input.len() / 2 + 1;
    let mut cursor =
        SearchCursor::in_range_normalized(&input, &[u16::from(b'a')], start..input.len() - 1, true)
            .unwrap();
    drop(input);
    assert_eq!(cursor.next().unwrap().range, start + 1..start + 3);
}

#[test]
fn normalized_empty_queries_and_windows_do_not_match() {
    let input = Text::from_lines(&[&[0xd835, 0xdc00]]).unwrap();
    assert!(
        SearchCursor::new_normalized(&input, &[], true)
            .next()
            .is_none()
    );
    let plan = replace_all_normalized(&input, &[], &Text::default(), true).unwrap();
    assert!(plan.is_empty());
    assert_eq!(plan.length(), input.len());
    let mut cursor = SearchCursor::in_range_normalized(&input, &[0xdc00], 1..1, false).unwrap();
    assert!(cursor.next().is_none());
    assert!(cursor.next().is_none());
    let reversed = std::ops::Range { start: 2, end: 1 };
    for range in [reversed, 1..3] {
        assert!(matches!(
            SearchCursor::in_range_normalized(&input, &[], range, true),
            Err(EditError::InvalidRange)
        ));
    }
}
