use std::ops::Range;

use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{jinja::JinjaDocument, liquid::LiquidDocument},
};
use serde_json::{Value, json};

fn folds(text: &Text, mut foldable: impl FnMut(usize, usize) -> Option<Range<usize>>) -> Value {
    let folds: Vec<_> = (1..=text.line_count())
        .map(|n| {
            let line = text.line(n).unwrap().range;
            foldable(line.start, line.end).map(|range| {
                assert!(text.is_valid_range(range.clone()));
                assert!((line.start..=line.end).contains(&range.start));
                assert!(line.end < range.end);
                [range.start, range.end]
            })
        })
        .collect();
    json!(folds)
}

#[test]
fn template_html_folding_matches_pinned_overlay_cases() {
    let mut failures = Vec::new();
    for row in include_str!("fixtures/template_mixed_folding.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(row).unwrap();
        let text = Text::new(row["source"].as_str().unwrap());
        let edit = row.get("edit").map(|edit| {
            let at = edit["at"].as_u64().unwrap() as usize;
            let insert = edit["insert"].as_str().unwrap();
            ChangeSet::single(Change::new(at..at, insert)).unwrap()
        });
        let (before, after) = match row["language"].as_str().unwrap() {
            "jinja" => {
                let doc = JinjaDocument::parse(text);
                let check = |doc: &JinjaDocument, expected: &Value| {
                    if let Some(nodes) = expected.get("nodes") {
                        let actual: Vec<_> = doc
                            .nodes()
                            .map(|node| {
                                let span = node.range();
                                json!([node.name(), span.start, span.end])
                            })
                            .collect();
                        assert_eq!(&json!(actual), nodes, "{}", row["name"]);
                    }
                    folds(doc.text(), |a, b| doc.foldable(a, b))
                };
                if row.get("nodes").is_some() {
                    assert!(doc.is_recovered());
                    assert_eq!(doc.reuse_stats().resumed_at, 0);
                }
                (
                    check(&doc, &row),
                    edit.map(|changes| check(&doc.reparse(&changes).unwrap(), &row["edit"])),
                )
            }
            "liquid" => {
                let doc = LiquidDocument::parse(text);
                let check = |doc: &LiquidDocument| folds(doc.text(), |a, b| doc.foldable(a, b));
                (
                    check(&doc),
                    edit.map(|changes| check(&doc.reparse(&changes).unwrap())),
                )
            }
            language => panic!("unexpected template language: {language}"),
        };
        for (actual, expected, phase) in [
            (Some(&before), row.get("folds"), "before"),
            (
                after.as_ref(),
                row.get("edit").and_then(|edit| edit.get("folds")),
                "after",
            ),
        ] {
            if actual != expected {
                failures.push(format!(
                    "{} {} {phase}: {actual:?}, expected {expected:?}",
                    row["language"], row["name"],
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn projected_fold_resolves_a_gap_after_many_html_siblings() {
    let mut source = "<b>é</b>\r\n".repeat(512);
    let start = source.len();
    let before_gap = "<div>";
    let body = "{{ value\r\n}}";
    source.push_str(before_gap);
    source.push_str(body);
    source.push_str("</div>");
    let first_end = start + before_gap.len() + body.find('\r').unwrap();
    let fold = start + before_gap.len()..start + before_gap.len() + body.len();
    let jinja = JinjaDocument::parse(Text::new(&source));
    let liquid = LiquidDocument::parse(Text::new(&source));
    assert_eq!(jinja.foldable(start, first_end), Some(fold.clone()));
    assert_eq!(liquid.foldable(start, first_end), Some(fold));
}

#[test]
fn projected_folds_reject_invalid_native_ranges() {
    let source = "🦀<div>{{ x\r\n }}</div>";
    let jinja = JinjaDocument::parse(Text::new(source));
    let liquid = LiquidDocument::parse(Text::new(source));
    for (from, to) in [(1, 4), (0, 3), (9, 2), (0, source.len() + 1)] {
        assert_eq!(jinja.foldable(from, to), None);
        assert_eq!(liquid.foldable(from, to), None);
    }
}
