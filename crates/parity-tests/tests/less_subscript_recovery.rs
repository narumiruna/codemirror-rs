use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        IndentOptions, StreamSettings, TagModifier,
        less::{LessDocument, LessNodeKind, less_completion_source},
    },
};
use serde_json::{Value, json};

#[test]
fn missing_subscript_closers_match_pinned_less() {
    for line in include_str!("fixtures/less_subscript_recovery.jsonl").lines() {
        let record: Value = serde_json::from_str(line).unwrap();
        let name = record["name"].as_str().unwrap();
        let source = record["source"].as_str().unwrap();
        let base = LessDocument::parse(Text::new(source));
        check(&base, &record["before"], name, "before");
        let cuts: Vec<_> = match record["cuts"].as_array() {
            Some(cuts) => cuts.iter().map(offset).collect(),
            None if record["cut"].is_null() => continue,
            None => vec![offset(&record["cut"])],
        };
        let mut after = source.to_owned();
        for &at in cuts.iter().rev() {
            assert_eq!(after.remove(at), ']');
        }
        let fresh = LessDocument::parse(Text::new(&after));
        let delete =
            ChangeSet::new(cuts.iter().map(|&at| Change::new(at..at + 1, "")).collect()).unwrap();
        let edited = base.reparse(&delete).unwrap();
        assert_eq!(edited.text().as_str(), after, "{name}: edited source");
        assert_eq!(edited.reuse_stats(), Default::default(), "{name}: recovery");
        check(&fresh, &record["edited"], name, "fresh");
        check(&edited, &record["edited"], name, "edited");

        let insert = ChangeSet::new(
            cuts.iter()
                .enumerate()
                .map(|(removed, at)| {
                    let at = at - removed;
                    Change::new(at..at, "]")
                })
                .collect(),
        )
        .unwrap();
        let restored = edited.reparse(&insert).unwrap();
        assert_eq!(restored.text().as_str(), source, "{name}: restored source");
        check(&restored, &record["before"], name, "restored");
        check(&base, &record["before"], name, "retained");
    }
}

#[test]
fn subscript_retry_requires_a_complete_parse_within_the_repair_budget() {
    let missing_bracket = ".a { width: @theme[key; color: red; }";
    let outside_budget = format!("{}{missing_bracket}", " ".repeat(256 * 1024));
    for (case, source) in [
        ("incomplete key", ".a { width: @theme[key + ; color: red; }"),
        (
            "one of two keys is incomplete",
            ".a { width: @theme[key; color: @other[key + ; }",
        ),
        ("over the repair budget", outside_budget.as_str()),
    ] {
        let doc = LessDocument::parse(Text::new(source));
        let mut children = doc.root().children();
        let error = children.next().unwrap();
        assert_eq!(error.kind(), LessNodeKind::Error, "{case}");
        assert_eq!(error.range(), 0..source.len(), "{case}");
        assert!(children.next().is_none(), "{case}");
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
    let highlights: Vec<_> = doc
        .highlights(0..doc.text().len())
        .unwrap()
        .map(|span| {
            let [tag] = span.tags else {
                panic!("expected one Less tag")
            };
            let suffix = match tag.modifiers() {
                [] => "",
                [TagModifier::Special] => ".special",
                modifiers => panic!("unexpected Less tag modifiers: {modifiers:?}"),
            };
            json!([
                span.range.start,
                span.range.end,
                format!("{}{suffix}", tag.name())
            ])
        })
        .collect();
    assert_eq!(
        json!(highlights),
        expected["highlights"],
        "{name}: {phase} styles"
    );
    for row in expected["lines"].as_array().unwrap() {
        let (from, to) = (offset(&row[0]), offset(&row[1]));
        let fold = doc.foldable(from, to).map(|range| [range.start, range.end]);
        let indent = |simulate_break, simulate_double_break| {
            doc.indentation(
                from,
                StreamSettings::default(),
                IndentOptions {
                    simulate_break,
                    simulate_double_break,
                    ..IndentOptions::default()
                },
            )
        };
        let actual = json!([
            from,
            to,
            fold,
            indent(None, false),
            indent(Some(from), false),
            indent(Some(from), true),
        ]);
        assert_eq!(actual, *row, "{name}: {phase} line at {from}");
    }
    for row in expected["completions"].as_array().unwrap() {
        let pos = offset(&row[0]);
        let complete = |explicit| {
            less_completion_source(doc, pos, explicit).map(|result| {
                let labels: Vec<_> = result
                    .options
                    .iter()
                    .map(|item| {
                        assert_eq!(item.kind.as_deref(), Some("variable"));
                        &item.label
                    })
                    .collect();
                json!([result.from, result.to, labels])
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
