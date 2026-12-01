//! Replay the direct RegExpCursor candidate predicate in pinned CodeMirror 6.7.3.

use codemirror_rs::{
    Text,
    search::{CursorOptions, RegExpCursor, SearchError, SearchMatch},
};
use serde_json::{Value, json};

fn hit(found: &SearchMatch<'_>) -> Vec<Value> {
    assert!(found.precise);
    assert_eq!(found.captures[0], Some(found.text));
    let mut result = vec![json!(found.range.start), json!(found.range.end)];
    result.extend(found.captures.iter().map(|capture| json!(capture)));
    result
}

#[test]
fn direct_regexp_candidate_tests_match_the_pinned_cursor() {
    for row in include_str!("fixtures/search_regexp_candidate_test.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "cursor")
    {
        let id = row["id"].as_str().unwrap();
        let source = row["doc"].as_str().unwrap();
        let text = Text::new(source);
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let rejected: Vec<usize> = serde_json::from_value(row["reject"].clone()).unwrap();
        let mut visits = Vec::new();
        let matches: Vec<_> = RegExpCursor::in_range_with_test(
            &text,
            row["pattern"].as_str().unwrap(),
            from..to,
            CursorOptions {
                ignore_case: row["ignoreCase"] == true,
                ..CursorOptions::default()
            },
            |found, input, start| {
                assert_eq!(input, &source[start..start + input.len()]);
                assert_eq!(found.text, &source[found.range.clone()]);
                let accept = !rejected.contains(&visits.len());
                let mut visit = hit(found);
                visit.splice(2..2, [json!(input), json!(start)]);
                visits.push(visit);
                accept
            },
        )
        .unwrap()
        .map(|found| hit(&found))
        .collect();
        assert_eq!(json!(matches), row["matches"], "matches: {id}");
        assert_eq!(json!(visits), row["visits"], "visits: {id}");
    }
}

#[test]
fn direct_regexp_candidate_test_only_sees_eligible_matches() {
    let text = Text::new("😀aba\nab ab");
    let options = CursorOptions {
        whole_word: true,
        ..CursorOptions::default()
    };
    let mut visits = Vec::new();
    let matches: Vec<_> = RegExpCursor::in_range(&text, "(ab)", 0..text.len(), options)
        .unwrap()
        .with_candidate_test(|found, _, _| {
            visits.push(found.range.clone());
            visits.len() > 1
        })
        .map(|found| found.range)
        .collect();
    assert_eq!(visits, [8..10, 11..13]);
    assert_eq!(matches, std::slice::from_ref(&(11..13)));

    let unexpected_test = |_: &SearchMatch<'_>, _: &str, _: usize| {
        panic!("invalid input must not call the candidate test")
    };
    assert!(matches!(
        RegExpCursor::in_range_with_test(&text, "ab", 1..text.len(), options, unexpected_test),
        Err(SearchError::InvalidRange)
    ));
    assert!(matches!(
        RegExpCursor::in_range_with_test(&text, "(", 0..text.len(), options, unexpected_test),
        Err(SearchError::InvalidRegExp(_))
    ));
}
