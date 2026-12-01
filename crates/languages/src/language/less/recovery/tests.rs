use serde_json::{Value, json};

use crate::{
    Change, ChangeSet, Text,
    language::{IndentOptions, StreamSettings},
};

use super::{
    super::{LessDocument, less_completion_source},
    repair_subscript,
};

#[test]
fn subscript_before_paren_matches_pinned_less() {
    for line in include_str!("subscript_before_paren.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let source = case["source"].as_str().unwrap();
        let base = LessDocument::parse(Text::new(source));
        check(&base, &case["before"], name, "before");
        if case["cut"].is_null() {
            continue;
        }
        let cut = offset(&case["cut"]);
        let mut after = source.to_owned();
        assert_eq!(after.remove(cut), ']');
        let fresh = LessDocument::parse(Text::new(&after));
        let delete = ChangeSet::single(Change::new(cut..cut + 1, "")).unwrap();
        let edited = base.reparse(&delete).unwrap();
        assert_eq!(edited.text().as_str(), after, "{name}: edited source");
        assert_eq!(edited.reuse_stats(), Default::default(), "{name}: recovery");
        check(&fresh, &case["edited"], name, "fresh");
        check(&edited, &case["edited"], name, "edited");
        let restore = ChangeSet::single(Change::new(cut..cut, "]")).unwrap();
        let restored = edited.reparse(&restore).unwrap();
        assert_eq!(restored.text().as_str(), source, "{name}: restored source");
        check(&restored, &case["before"], name, "restored");
    }
}

#[test]
fn subscript_before_paren_retry_requires_one_complete_subscript_repair() {
    for source in [
        ".mixin(@theme[key + ) {}",
        "@media (@theme[key + ) { .a {} }",
        ".a { width: fn(@theme[key + ); }",
        ".a { width: fn(@theme[key); color: fn(@theme[key); }",
    ] {
        let at = source.find(')').unwrap();
        assert!(repair_subscript(source, at).is_none(), "{source}");
    }
}

fn check(doc: &LessDocument, expected: &Value, name: &str, phase: &str) {
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let range = node.range();
            let depth = std::iter::successors(node.parent(), |node| node.parent()).count();
            json!([node.kind().name(), range.start, range.end, depth])
        })
        .collect();
    assert_eq!(json!(nodes), expected["nodes"], "{name}: {phase} tree");
    for row in expected["lines"].as_array().unwrap() {
        let (from, to) = (offset(&row[0]), offset(&row[1]));
        let fold = doc.foldable(from, to).map(|range| [range.start, range.end]);
        let indent = doc.indentation(from, StreamSettings::default(), IndentOptions::default());
        assert_eq!(
            json!([from, to, fold, indent]),
            *row,
            "{name}: {phase} line at {from}"
        );
    }
    for row in expected["completions"].as_array().unwrap() {
        let pos = offset(&row[0]);
        let complete = |explicit| {
            less_completion_source(doc, pos, explicit).map(|result| {
                let options: Vec<_> = result
                    .options
                    .iter()
                    .map(|item| json!([item.label, item.kind]))
                    .collect();
                json!([result.from, result.to, options])
            })
        };
        assert_eq!(
            json!([pos, complete(false), complete(true)]),
            *row,
            "{name}: {phase} completion at {pos}"
        );
    }
}

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
