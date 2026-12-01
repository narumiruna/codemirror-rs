use std::ops::Range;

use codemirror_rs::{
    Text,
    search::{CursorOptions, SearchCursor, SearchError},
};
use serde_json::{Value, json};

fn normalize(name: &str, input: &str) -> String {
    match name {
        "remove" => input.replace(['ß', '\u{301}'], ""),
        "append" => input.replace('ß', "ßs"),
        "expand" => input.replace('ß', "ss"),
        "astral" => input.replace('🦀', "🦁x"),
        "upper" => input.to_uppercase(),
        "trim" => input.trim().to_owned(),
        "sigma" => input.replace('!', "ΟΣ"),
        _ => panic!("unknown normalizer {name}"),
    }
}

#[test]
fn custom_normalizers_match_pinned_cursor_behavior() {
    let mut differences = Vec::new();
    for line in include_str!("fixtures/search_literal_normalizers.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        let source = row["doc"].as_str().unwrap();
        let text = Text::new(source);
        let query = row["query"].as_str().unwrap();
        let [from, to]: [usize; 2] = serde_json::from_value(row["scan"].clone()).unwrap();
        let reject: Vec<usize> = if row["reject"].is_null() {
            Vec::new()
        } else {
            serde_json::from_value(row["reject"].clone()).unwrap()
        };
        let options = CursorOptions {
            ignore_case: row["ignoreCase"] == true,
            ..CursorOptions::default()
        };
        let name = row["normalize"].as_str().unwrap();
        let mut normalizations = Vec::new();
        let mut candidates = Vec::new();
        let mut cursor =
            SearchCursor::in_range_with_normalizer(&text, query, from..to, options, |input| {
                normalizations.push(input.to_owned());
                normalize(name, input)
            })
            .unwrap()
            .with_candidate_test(|range, fragment, start| {
                let allowed = !reject.contains(&range.start);
                candidates.push(json!([range.start, range.end, fragment, start]));
                allowed
            });
        let overlapping = row["overlapping"] == true;
        let mut hits = Vec::new();
        while let Some(hit) = if overlapping {
            cursor.next_overlapping()
        } else {
            cursor.next()
        } {
            assert_eq!(hit.text, &source[hit.range.clone()], "{id}");
            hits.push(json!([hit.range.start, hit.range.end, hit.precise]));
        }
        assert!(cursor.next().is_none(), "{id}");
        drop(cursor);
        for (key, actual) in [
            ("hits", json!(hits)),
            ("candidates", json!(candidates)),
            ("normalizations", json!(normalizations)),
        ] {
            if actual != row[key] {
                differences.push(format!("{id}, {key}: expected {}, got {actual}", row[key]));
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn invalid_byte_ranges_do_not_call_the_normalizer() {
    let text = Text::new("🦀x");
    for (start, end) in [(1, 5), (0, 6), (5, 4)] {
        assert!(matches!(
            SearchCursor::in_range_with_normalizer(
                &text,
                "x",
                Range { start, end },
                CursorOptions::default(),
                |_| panic!("invalid range")
            ),
            Err(SearchError::InvalidRange)
        ));
    }
}
