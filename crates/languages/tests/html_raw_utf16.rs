use codemirror_languages::language::{
    html::{HtmlOptions, parse_raw_utf16, parse_raw_utf16_ranges},
    lezer::{ParseError, SyntaxTree},
};
use serde_json::{Value, json};

fn snapshot(parsed: Result<SyntaxTree, ParseError>) -> Value {
    match parsed {
        Ok(tree) => {
            assert!(!tree.has_incremental_state());
            let mut pending = vec![(0, tree.root())];
            let mut nodes = Vec::new();
            while let Some((depth, node)) = pending.pop() {
                let range = node.range();
                nodes.push(json!([
                    depth,
                    node.term(),
                    node.name(),
                    range.start,
                    range.end,
                    node.is_error(),
                ]));
                pending.extend(node.children().rev().map(|child| (depth + 1, child)));
            }
            json!({"nodes": nodes})
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected parse failure: {error}"),
    }
}

#[test]
fn raw_html_matches_pinned_oracle_rows() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/html_raw_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let options = HtmlOptions {
            self_closing_tags: row["selfClosingTags"].as_bool().unwrap(),
            match_closing_tags: row["matchClosingTags"].as_bool().unwrap(),
        };
        let units = serde_json::from_value::<Vec<u16>>(row["units"].clone()).unwrap();
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let actual = snapshot(parse_raw_utf16(&units, options, strict));
            if actual != row[key] {
                mismatches.push(format!(
                    "{} {options:?} {key}:\nactual   {actual}\nexpected {}",
                    row["name"], row[key]
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn ranged_html_matches_pinned_oracle_rows() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/html_raw_utf16_ranges.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let options = HtmlOptions {
            self_closing_tags: row["selfClosingTags"].as_bool().unwrap(),
            match_closing_tags: row["matchClosingTags"].as_bool().unwrap(),
        };
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let bounds: Vec<[usize; 2]> = serde_json::from_value(row["ranges"].clone()).unwrap();
        let ranges: Vec<_> = bounds.into_iter().map(|[from, to]| from..to).collect();
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let actual = snapshot(parse_raw_utf16_ranges(&units, &ranges, options, strict));
            if actual != row[key] {
                mismatches.push(format!(
                    "{} {options:?} {key}:\nactual   {actual}\nexpected {}",
                    row["name"], row[key]
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn ranged_html_validates_original_offsets() {
    let units: Vec<_> = "--<a>😀</a>".encode_utf16().collect();
    for (ranges, offset, end) in [
        ([2..6, 5..8], 5, 8),
        ([3..4, 2..3], 2, 3),
        ([0..1, 2..2], 2, 2),
        ([0..1, std::ops::Range { start: 3, end: 2 }], 3, 2),
        ([0..1, 2..usize::MAX], 2, usize::MAX),
    ] {
        for strict in [true, false] {
            assert_eq!(
                parse_raw_utf16_ranges(&units, &ranges, HtmlOptions::default(), strict)
                    .unwrap_err(),
                ParseError::InvalidInputRange { offset, end },
            );
        }
    }
}

#[test]
fn ranged_html_keeps_bounded_work() {
    // In a long sequence of ampersands without a semicolon, the entity
    // scanner repeatedly looks ahead without finding a named reference.
    let origin = 7;
    let end = origin + 4096;
    let units = vec![u16::from(b'&'); end + 2];
    let ranges = [origin..origin + 2000, origin + 2001..end];
    for strict in [true, false] {
        assert!(matches!(
            parse_raw_utf16_ranges(&units, &ranges, HtmlOptions::default(), strict),
            Err(ParseError::LimitExceeded { offset }) if (origin..=end).contains(&offset)
        ));
    }
}
