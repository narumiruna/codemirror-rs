use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        IndentOptions, StreamSettings, TagModifier,
        lezer::ReuseStats,
        php::{PhpDocument, PhpOptions},
    },
};
use serde_json::{Value, json};

const ORACLE: &str = include_str!("fixtures/php_recovery.jsonl");

#[test]
fn php_recovery_and_fix_match_pinned_editor() {
    let mut differences = Vec::new();
    for line in ORACLE.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let label = row["label"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let options = PhpOptions {
            plain: row["plain"].as_bool().unwrap(),
            ..PhpOptions::default()
        };
        let before = PhpDocument::parse_with_options(Text::new(source), options);
        assert!(before.is_recovered(), "{label}");
        assert_eq!(before.reuse_stats(), ReuseStats::default(), "{label}");
        compare(&mut differences, label, "before", &before, &row["before"]);

        let [from, insert] = row["edit"].as_array().unwrap().as_slice() else {
            panic!("{label}: expected one insertion")
        };
        let from = from.as_u64().unwrap() as usize;
        let insert = insert.as_str().unwrap();
        let changes = ChangeSet::single(Change::new(from..from, insert)).unwrap();
        let after = before.reparse(&changes).unwrap();
        assert!(!after.is_recovered(), "{label} after repair");
        assert_eq!(
            after.reuse_stats(),
            ReuseStats::default(),
            "{label} after repair"
        );
        compare(&mut differences, label, "reparse", &after, &row["after"]);
        let fresh = PhpDocument::parse_with_options(after.text().clone(), options);
        compare(&mut differences, label, "fresh", &fresh, &row["after"]);

        let undo = ChangeSet::single(Change::new(from..from + insert.len(), "")).unwrap();
        let undone = after.reparse(&undo).unwrap();
        assert_eq!(undone.text().as_str(), source, "{label} after undo");
        assert!(undone.is_recovered(), "{label} after undo");
        assert_eq!(
            undone.reuse_stats(),
            ReuseStats::default(),
            "{label} after undo"
        );
        compare(&mut differences, label, "undo", &undone, &row["before"]);
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn php_recovery_respects_existing_logical_size_cap() {
    let prefix = "echo 1;\r\n";
    let suffix = "\r\n$x = [";
    let spaces = " ".repeat(64 * 1024 - "echo 1;\n\n$x = [".len());
    let options = PhpOptions {
        plain: true,
        ..PhpOptions::default()
    };
    let at_cap =
        PhpDocument::parse_with_options(Text::new(format!("{prefix}{spaces}{suffix}")), options);
    assert!(at_cap.is_recovered());
    assert_eq!(
        at_cap.root().children().next().unwrap().name(),
        "EchoStatement"
    );
    assert_eq!(
        at_cap.root().children().next_back().unwrap().name(),
        "ExpressionStatement"
    );

    let above_cap =
        PhpDocument::parse_with_options(Text::new(format!("{prefix}{spaces} {suffix}")), options);
    assert!(above_cap.is_recovered());
    assert_eq!(above_cap.reuse_stats(), ReuseStats::default());
    let mut children = above_cap.root().children();
    let error = children.next().unwrap();
    assert_eq!(error.name(), "⚠");
    assert_eq!(error.range(), 0..above_cap.text().len());
    assert!(children.next().is_none());
}

fn compare(
    differences: &mut Vec<String>,
    label: &str,
    phase: &str,
    doc: &PhpDocument,
    want: &Value,
) {
    let got = snapshot(doc);
    for key in ["nodes", "outer", "highlights", "lines"] {
        if got[key] != want[key] {
            differences.push(format!(
                "{label} {phase} {key}:\n  got {}\n want {}",
                got[key], want[key]
            ));
        }
    }
}

fn snapshot(doc: &PhpDocument) -> Value {
    let bounds = |range: std::ops::Range<usize>| [range.start, range.end];
    let mut nodes = Vec::new();
    let mut pending = vec![(doc.root(), None)];
    while let Some((node, parent)) = pending.pop() {
        let range = node.range();
        assert!(doc.text().slice(range.clone()).is_some());
        let index = nodes.len();
        nodes.push(json!([node.name(), range.start, range.end, parent]));
        pending.extend(node.children().rev().map(|child| (child, Some(index))));
    }
    let outer = doc.html().map(|outer| {
        outer
            .source_ranges(0..outer.document().text().len())
            .unwrap()
            .into_iter()
            .map(bounds)
            .collect::<Vec<_>>()
    });
    let highlights: Vec<_> = doc
        .highlights(0..doc.text().len())
        .unwrap()
        .map(|span| {
            let style = span
                .tags
                .iter()
                .map(|tag| {
                    let mut name = tag.name().to_owned();
                    for modifier in tag.modifiers() {
                        name.push_str(match modifier {
                            TagModifier::Definition => ".definition",
                            TagModifier::Function => ".function",
                            TagModifier::Special => ".special",
                            _ => panic!("unexpected modifier {modifier:?}"),
                        });
                    }
                    name
                })
                .collect::<Vec<_>>()
                .join(" ");
            json!([span.range.start, span.range.end, style])
        })
        .collect();
    let lines: Vec<_> = (1..=doc.text().line_count())
        .map(|n| {
            let line = doc.text().line(n).unwrap();
            let indent = doc.indentation(
                line.range.start,
                StreamSettings::default(),
                IndentOptions::default(),
            );
            let fold = doc.foldable(line.range.start, line.range.end).map(bounds);
            json!([indent, fold])
        })
        .collect();
    json!({"nodes": nodes, "outer": outer, "highlights": highlights, "lines": lines})
}
