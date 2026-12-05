use codemirror_languages::language::{
    css::{self, CssTop},
    javascript::{self, JavascriptOptions, JavascriptTop},
    lezer::{ParseError, SyntaxTree},
};
use serde_json::{Value, json};

#[test]
fn raw_utf16_ranges_match_pinned_trees_and_strict_offsets() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/css_javascript_utf16_ranges.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let bounds: Vec<[usize; 2]> = serde_json::from_value(row["ranges"].clone()).unwrap();
        let ranges: Vec<_> = bounds.into_iter().map(|[from, to]| from..to).collect();
        let dialect = row["dialect"].as_str().unwrap();
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let parsed = match row["top"].as_str().unwrap() {
                top @ ("StyleSheet" | "Styles") => css::parse_raw_utf16_ranges(
                    if top == "Styles" {
                        CssTop::Styles
                    } else {
                        CssTop::Sheet
                    },
                    &units,
                    &ranges,
                    strict,
                ),
                top @ ("Script" | "SingleExpression") => javascript::parse_raw_utf16_ranges(
                    if top == "Script" {
                        JavascriptTop::Script
                    } else {
                        JavascriptTop::SingleExpression
                    },
                    JavascriptOptions {
                        typescript: dialect.contains("ts"),
                        jsx: dialect.contains("jsx"),
                    },
                    &units,
                    &ranges,
                    strict,
                ),
                top => panic!("unexpected top rule: {top}"),
            };
            let actual = snapshot(parsed);
            if actual != row[key] {
                mismatches.push(format!(
                    "{} {key}:\nactual   {actual}\nexpected {}",
                    row["name"], row[key]
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn validates_ranges_in_source_coordinates() {
    let units = [0; 16];
    for (ranges, offset, end) in [
        ([5..9, 8..10], 8, 10),
        ([3..4, 7..7], 7, 7),
        ([4..8, 12..17], 12, 17),
    ] {
        let expected = ParseError::InvalidInputRange { offset, end };
        assert_eq!(
            css::parse_raw_utf16_ranges(CssTop::Sheet, &units, &ranges, true).unwrap_err(),
            expected
        );
        assert_eq!(
            javascript::parse_raw_utf16_ranges(
                JavascriptTop::Script,
                JavascriptOptions::default(),
                &units,
                &ranges,
                true
            )
            .unwrap_err(),
            expected
        );
    }
}

#[test]
fn javascript_ranges_keep_the_unit_buffer_limit() {
    let units = vec![0; (1 << 20) + 1];
    let ranges = [5..6, 9..10];
    for strict in [true, false] {
        assert_eq!(
            javascript::parse_raw_utf16_ranges(
                JavascriptTop::Script,
                JavascriptOptions::default(),
                &units,
                &ranges,
                strict
            )
            .unwrap_err(),
            ParseError::LimitExceeded { offset: 5 }
        );
    }
}

fn snapshot(parsed: Result<SyntaxTree, ParseError>) -> Value {
    match parsed {
        Ok(tree) => {
            assert!(!tree.has_incremental_state());
            assert!(tree.configured_node_types().is_none());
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
