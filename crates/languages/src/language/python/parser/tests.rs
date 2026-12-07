use serde_json::{Value, json};

use super::*;
use crate::language::python::python_language;

fn rows() -> impl Iterator<Item = Value> {
    include_str!("../../../../tests/fixtures/markdown_unit_python.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn ranges(row: &Value) -> Vec<Range<usize>> {
    serde_json::from_value::<Vec<(usize, usize)>>(row.clone())
        .unwrap()
        .into_iter()
        .map(|(from, to)| from..to)
        .collect()
}

fn snapshot(parsed: Result<SyntaxTree, ParseError>, ranges: &[Range<usize>]) -> Value {
    match parsed {
        Ok(tree) => {
            let origin = ranges[0].start;
            assert_eq!(tree.root().range(), 0..ranges.last().unwrap().end - origin);
            let mut stack = vec![(0, tree.root_at(origin).unwrap())];
            let mut rows = Vec::new();
            while let Some((depth, node)) = stack.pop() {
                let range = node.range();
                rows.push(json!([
                    depth,
                    node.term(),
                    node.name(),
                    range.start,
                    range.end
                ]));
                stack.extend(node.children().rev().map(|child| (depth + 1, child)));
            }
            json!(rows)
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("{error:?}"),
    }
}

#[test]
fn exact_range_tokens_context_and_errors_match_the_replay() {
    for row in rows().filter(|row| row.get("raw").is_some()) {
        let case = &row["raw"];
        let units: Vec<u16> = serde_json::from_value(case["units"].clone()).unwrap();
        let ranges = ranges(&case["ranges"]);
        for (mode, strict) in [("strict", true), ("permissive", false)] {
            let result = parse_raw_utf16_ranges(&units, &ranges, strict);
            assert_eq!(
                snapshot(result, &ranges),
                case[mode],
                "{} {mode}",
                row["name"]
            );
        }
    }
}

#[test]
fn arbitrary_seams_can_expose_an_excluded_unit_in_the_pin() {
    let row = rows()
        .find_map(|mut row| row.get_mut("seam").map(Value::take))
        .unwrap();
    let ranges = ranges(&row["ranges"]);
    let strict = python_language().configure(Some(true), None);
    for witness in row["witness"].as_array().unwrap() {
        let units: Vec<u16> = serde_json::from_value(witness["units"].clone()).unwrap();
        // The generic native stream does not observe the gap. It must not
        // be advertised as a pinned Python parse of arbitrary selections.
        let parsed = parse_raw_utf16_ranges(&units, &ranges, true);
        assert_eq!(snapshot(parsed, &ranges), row["witness"][0]["strict"]);
        assert!(matches!(
            strict.parse_markdown_utf16(&units, &ranges),
            Err(ParseError::InvalidInputRange { offset: 1, end: 2 })
        ));
    }
    assert_eq!(row["witness"][1]["strict"], json!({"offset": 3}));
}

#[test]
fn strict_markdown_error_is_at_the_selected_eof() {
    let row = rows().find(|row| row["omitted"] == true).unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let units = lines.join(&u16::from(b'\n'));
    let ranges = ranges(&row["failedRanges"]);
    let strict = python_language().configure(Some(true), None);
    assert!(matches!(strict.parse_markdown_utf16(&units, &ranges),
        Err(ParseError::UnexpectedToken { offset, .. })
            if json!(offset) == row["offset"] && offset == ranges.last().unwrap().end));
}

#[test]
fn large_inputs_use_grammar_work_not_an_absolute_size_cutoff() {
    use crate::language::python::PythonDocument;
    for line in include_str!("../../../../tests/fixtures/python_large_input.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = format!(
            "{}{}{}",
            row["prefix"].as_str().unwrap(),
            row["fill"]
                .as_str()
                .unwrap()
                .repeat(row["count"].as_u64().unwrap() as usize),
            row["tail"].as_str().unwrap()
        );
        let units: Vec<u16> = source.encode_utf16().collect();
        let parts = row.get("ranges").map(ranges);
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let (parsed, origin) = match &parts {
                Some(parts) => (
                    parse_raw_utf16_ranges(&units, parts, strict),
                    parts[0].start,
                ),
                None => (parse_raw_utf16(&units, strict), 0),
            };
            let actual = match parsed {
                Ok(tree) => {
                    let mut nodes = Vec::new();
                    let mut stack = vec![(0, tree.root_at(origin).unwrap())];
                    while let Some((depth, node)) = stack.pop() {
                        let r = node.range();
                        nodes.push(json!([depth, node.name(), r.start, r.end]));
                        stack.extend(node.children().rev().map(|n| (depth + 1, n)));
                    }
                    json!({"nodes": nodes})
                }
                Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
                Err(e) => panic!("{e}"),
            };
            assert_eq!(actual, row[key], "{key}: {}", row["tail"]);
        }
        if let Some(expected) = row.get("bytes") {
            let doc = PythonDocument::parse(Text::new(source));
            let actual: Vec<_> = doc
                .nodes()
                .map(|node| {
                    let r = node.range();
                    let depth = std::iter::successors(node.parent(), |n| n.parent()).count();
                    json!([depth, node.name(), r.start, r.end])
                })
                .collect();
            assert_eq!(
                json!({"nodes": actual}),
                *expected,
                "bytes: {}",
                row["tail"]
            );
        }
    }
}

#[test]
fn range_checks_and_stack_errors_use_absolute_coordinates() {
    for (parts, offset, end) in [
        (vec![1..3, 2..4], 2, 4),
        (vec![1..2, 3..3, 5..6], 3, 3),
        (vec![1..2, 4..10], 4, 10),
    ] {
        assert!(matches!(parse_raw_utf16_ranges(&[0; 6], &parts, true),
            Err(ParseError::InvalidInputRange { offset: from, end: to }) if (from, to) == (offset, end)));
    }

    let nested = |depth| {
        let prefix = "😀\nx = (\n";
        let tail = format!("{}0{})", "[".repeat(depth), "]".repeat(depth));
        let units: Vec<_> = format!("{prefix}> {tail}").encode_utf16().collect();
        let end = prefix.encode_utf16().count();
        let last = units.len();
        (units, [3..end, end + 2..last])
    };
    let (units, ranges) = nested(256);
    for strict in [true, false] {
        let tree = python_language()
            .configure(Some(strict), None)
            .parse_markdown_utf16(&units, &ranges)
            .unwrap();
        assert_eq!(tree.root().range(), 0..units.len() - 3);
    }

    let (units, ranges) = nested(3200);
    assert!(matches!(
        python_language()
            .configure(Some(true), None)
            .parse_markdown_utf16(&units, &ranges),
        Err(ParseError::UnexpectedToken { offset: 2808, .. })
    ));
}
