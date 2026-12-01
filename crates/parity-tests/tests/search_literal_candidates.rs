//! Replay direct literal cursor candidates from the pinned Search package.

use std::ops::Range;

use codemirror_rs::{
    Text,
    search::{CursorOptions, SearchCursor},
};
use serde_json::{Value, json};

#[test]
fn literal_cursor_candidates_match_the_pin() {
    for line in include_str!("fixtures/search_literal_candidates.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["kind"] != "cursor" {
            continue;
        }
        let id = row["id"].as_str().unwrap();
        let text = Text::new(row["doc"].as_str().unwrap());
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let reject: Vec<usize> = serde_json::from_value(row["reject"].clone()).unwrap();
        let steps = row["steps"].as_array().unwrap();
        let mut visits = Vec::new();
        let mut matches = Vec::new();
        {
            let mut cursor = SearchCursor::in_range_with_test(
                &text,
                row["query"].as_str().unwrap(),
                from..to,
                CursorOptions {
                    ignore_case: row["ignoreCase"].as_bool().unwrap(),
                    ..Default::default()
                },
                |range: Range<usize>, buffer, start| {
                    let accept = !reject.contains(&visits.len());
                    visits.push(json!([range.start, range.end, buffer, start, accept]));
                    accept
                },
            )
            .unwrap();
            loop {
                let hit = match steps
                    .get(matches.len())
                    .or_else(|| steps.last())
                    .unwrap()
                    .as_str()
                {
                    Some("next") => cursor.next(),
                    Some("overlap") => cursor.next_overlapping(),
                    _ => panic!("unknown cursor step"),
                };
                let Some(hit) = hit else { break };
                matches.push(json!([
                    hit.range.start,
                    hit.range.end,
                    hit.text,
                    hit.precise
                ]));
            }
            assert!(cursor.next().is_none(), "{id}");
            assert!(cursor.next_overlapping().is_none(), "{id}");
        }
        assert_eq!(json!(visits), row["visits"], "{id}");
        assert_eq!(json!(matches), row["matches"], "{id}");
    }
}

#[test]
fn literal_cursor_candidate_test_runs_after_whole_word() {
    let text = Text::new("concat cat cat");
    let mut visits = Vec::new();
    let matches: Vec<_> = SearchCursor::in_range_with_test(
        &text,
        "cat",
        0..text.len(),
        CursorOptions {
            whole_word: true,
            ..Default::default()
        },
        |range, _, _| {
            visits.push(range.clone());
            range.start != 7
        },
    )
    .unwrap()
    .map(|hit| hit.range)
    .collect();
    assert_eq!(visits, [7..10, 11..14]);
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0], 11..14);
}
