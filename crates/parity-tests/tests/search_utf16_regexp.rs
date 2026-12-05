use std::ops::Range;

use codemirror_rs::{
    search::SearchError,
    utf16::{
        Text,
        search::{RegExpCursor, RegExpError},
    },
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_utf16_regexp.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn input(row: &Value) -> (Text, Vec<u16>, Range<usize>, bool) {
    let mut lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let pad: usize = serde_json::from_value(row["pad"].clone()).unwrap();
    lines[0].splice(0..0, std::iter::repeat_n(u16::from(b'x'), pad));
    let lines: Vec<_> = lines.iter().map(Vec::as_slice).collect();
    let [from, to] = serde_json::from_value(row["range"].clone()).unwrap();
    (
        Text::from_lines(&lines).unwrap(),
        serde_json::from_value(row["pattern"].clone()).unwrap(),
        from..to,
        row["ignoreCase"].as_bool().unwrap(),
    )
}

#[test]
fn cursor_matches_pinned_unit_ranges_and_capture_values() {
    let mut failures = Vec::new();
    for row in rows() {
        let name = row["name"].as_str().unwrap();
        let (doc, pattern, range, ignore_case) = input(&row);
        let mut cursor = RegExpCursor::in_range(&doc, &pattern, range, ignore_case)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let hits = cursor
            .by_ref()
            .take(doc.len() + 2)
            .map(|hit| json!([hit.range.start, hit.range.end, hit.captures]))
            .collect();
        let actual = Value::Array(hits);
        if actual != row["matches"] {
            failures.push(format!("{name}: expected {}, got {actual}", row["matches"]));
        }
        assert!(cursor.next().is_none(), "{name}: cursor did not finish");
    }
    assert!(
        failures.is_empty(),
        "pinned differences:\n{}",
        failures.join("\n")
    );
}

#[test]
fn a_storage_leaf_edge_does_not_split_a_pair() {
    let mut line = vec![u16::from(b'x'); 1023];
    line.extend([0xd83d, 0xde00]);
    let doc = Text::from_lines(&[&line]).unwrap();
    let pattern: Vec<_> = "(😀)".encode_utf16().collect();
    let hit = RegExpCursor::new(&doc, &pattern).unwrap().next().unwrap();
    assert_eq!(hit.range, 1023..1025);
    assert_eq!(hit.captures[1], Some(vec![0xd83d, 0xde00]));
}

#[test]
fn invalid_ranges_and_patterns_without_small_static_bounds_are_rejected() {
    let doc = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    for range in [Range { start: 2, end: 1 }, 0..3] {
        assert!(matches!(
            RegExpCursor::in_range(&doc, &[], range, false),
            Err(RegExpError::InvalidRange),
        ));
    }
    for pattern in [
        "(?=a*)a".into(),
        "(?<=a+)b".into(),
        "(a?){2,1}b+".into(),
        "(a?){0,2}+b+".into(),
        "((a?)*){0,768}b+".into(),
        format!("{}a?{}b+", "(?:".repeat(13), ")".repeat(13)),
        format!("(a?)*{}", "b".repeat(380)),
        "(?i-u:a+)".into(),
        r"\p{General_Category=Ascii}+".into(),
        r"[\d-x]+".into(),
        r"\-+".into(),
        r"a+\k<missing>".into(),
        "a{5,3}b+".into(),
        "a{9999999999999999999999999999,}".into(),
        "(?:(?:ab){32}){32}c+".into(),
        "a{17}".into(),
        "[+]{17}".into(),
        r"\+{17}".into(),
        "(?:(?:a|b){8}){8}".into(),
        format!("{}a{}", "(?:".repeat(13), ")".repeat(13)),
        "a".repeat(385),
        r"[\u{+D800}]".into(),
        r"\1".into(),
        r"(\2)".into(),
        r"(\1+)".into(),
        r"(?<n>\k<n>)(?<n>x)".into(),
        r"(a)\k<missing>".into(),
        r"(a+)\1".into(),
        r"((?:a|b){8})\1".into(),
        r"(a)(\1)(\2)".into(),
        r"(a)\1\1\1\1".into(),
        // The source fits, but guarding the reference exceeds the byte cap.
        format!(r"(a)\1{}", "x".repeat(320)),
    ] {
        let units: Vec<_> = pattern.encode_utf16().collect();
        assert!(
            matches!(
                RegExpCursor::new(&doc, &units),
                Err(RegExpError::Pattern(SearchError::InvalidRegExp(_))),
            ),
            "{pattern}"
        );
    }
    for pattern in [r"(K+)\1", "(?:(?:ab){32}){32}c+"] {
        let units: Vec<_> = pattern.encode_utf16().collect();
        assert!(
            matches!(
                RegExpCursor::in_range(&doc, &units, 0..doc.len(), true),
                Err(RegExpError::Pattern(SearchError::InvalidRegExp(_))),
            ),
            "{pattern}",
        );
    }
    assert!(matches!(
        RegExpCursor::new(&doc, &[b'\\' as u16, 0xd800]),
        Err(RegExpError::Pattern(SearchError::InvalidRegExp(_))),
    ));
}
