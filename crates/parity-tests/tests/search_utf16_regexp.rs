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
    let mut doc = Text::from_lines(&lines).unwrap();
    if let Some(edits) = row["edits"].as_array() {
        for edit in edits {
            let [from, to] = serde_json::from_value(edit.clone()).unwrap();
            doc = doc.replace(from..to, &Text::default()).unwrap();
        }
    }
    if let Some(requests) = row["prime"].as_array() {
        for request in requests {
            let (pattern, from, to): (String, usize, usize) =
                serde_json::from_value(request.clone()).unwrap();
            RegExpCursor::in_range(
                &doc,
                &pattern.encode_utf16().collect::<Vec<_>>(),
                from..to,
                row["ignoreCase"] == true,
            )
            .unwrap();
        }
    }
    let [from, to] = serde_json::from_value(row["range"].clone()).unwrap();
    (
        doc,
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
        let mut hits = Vec::new();
        while let Some(hit) = cursor
            .try_next()
            .unwrap_or_else(|err| panic!("{name}: {err}"))
        {
            assert!(
                hits.len() <= doc.len() + 1,
                "{name}: cursor did not advance"
            );
            hits.push(json!([hit.range.start, hit.range.end, hit.captures]));
        }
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
fn only_later_windows_on_the_same_logical_node_observe_a_warm_cache() {
    let line: Vec<_> = "ßssßxxxxxxxxx".encode_utf16().collect();
    let make = || Text::from_lines(&[&line, &[0xd800]]).unwrap();
    let doc = make();
    let independent = make();
    assert_eq!(doc, independent);
    let pattern: Vec<_> = r"(ßs+)\1|(?:\n)(?!)".encode_utf16().collect();
    let cursor = |doc| RegExpCursor::in_range(doc, &pattern, 0..13, true).unwrap();
    let mut already_open = cursor(&doc);
    let alias = doc.clone();
    RegExpCursor::new(&alias, &[10]).unwrap();
    let mut warm = cursor(&doc);
    assert!(already_open.try_next().unwrap().is_none());
    assert!(cursor(&independent).try_next().unwrap().is_none());
    // Even a same-unit edit gets a new cache. It cannot cool the old one.
    let edited = doc
        .replace(14..15, &Text::from_units(&[0xd800]).unwrap())
        .unwrap();
    assert_eq!(doc, edited);
    assert!(
        RegExpCursor::in_range(&edited, &pattern, 0..13, true)
            .unwrap()
            .try_next()
            .unwrap()
            .is_none()
    );
    let hit = warm.try_next().unwrap().unwrap();
    assert_eq!(hit.range, 0..4);
    assert_eq!(
        hit.captures,
        [Some(line[..4].to_vec()), Some(line[..2].to_vec())]
    );
    assert!(warm.try_next().unwrap().is_none());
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
fn vm_fallback_accepts_patterns_outside_static_tiers_but_not_invalid_syntax() {
    let doc = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    for range in [Range { start: 2, end: 1 }, 0..3] {
        assert!(matches!(
            RegExpCursor::in_range(&doc, &[], range, false),
            Err(RegExpError::InvalidRange),
        ));
    }
    for pattern in [
        "(?=a*)+a",
        "(?<=a+)?b",
        "(a?){2,1}b+",
        "(a?){0,2}+b+",
        "(?i-u:a+)",
        r"\p{General_Category=Ascii}+",
        r"[\d-x]+",
        r"\-+",
        r"a+\k<missing>",
        "a{5,3}b+",
        r"[\u{+D800}]",
        r"\1",
        r"(\2)",
        r"(?<n>\k<n>)(?<n>x)",
        r"(a)\k<missing>",
    ] {
        let units: Vec<_> = pattern.encode_utf16().collect();
        assert!(
            matches!(
                RegExpCursor::new(&doc, &units),
                Err(RegExpError::Pattern(_))
            ),
            "{pattern}"
        );
    }
    for pattern in [
        "((a?)*){0,768}b+".into(),
        format!("{}a?{}b+", "(?:".repeat(13), ")".repeat(13)),
        format!("(a?)*{}", "b".repeat(380)),
        "(?:(?:ab){32}){32}c+".into(),
        "a{17}".into(),
        "[+]{17}".into(),
        r"\+{17}".into(),
        "(?:(?:a|b){8}){8}".into(),
        format!("{}a{}", "(?:".repeat(13), ")".repeat(13)),
        "a".repeat(385),
        r"(?<=\1(a+))b".into(),
        r"(a+)\1".into(),
        r"((?:a|b){8})\1".into(),
        r"(a)\1\1\1\1".into(),
        format!(r"(a)\1{}", "x".repeat(320)),
        r"(a)(\1)(\2)".into(),
        r"(K+)\1".into(),
    ] {
        let units: Vec<_> = pattern.encode_utf16().collect();
        for ignore_case in [false, true] {
            assert!(
                RegExpCursor::in_range(&doc, &units, 0..doc.len(), ignore_case).is_ok(),
                "{pattern}"
            );
        }
    }
    let deep: Vec<_> = format!("{}a{}", "(?:".repeat(512), ")".repeat(512))
        .encode_utf16()
        .collect();
    assert!(RegExpCursor::new(&doc, &deep).is_ok());
    assert!(matches!(
        RegExpCursor::new(&doc, &[b'\\' as u16, 0xd800]),
        Err(RegExpError::Pattern(SearchError::InvalidRegExp(_))),
    ));
}
