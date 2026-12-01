use codemirror_rs::{
    Change, ChangeSet, Text,
    language::html::{HtmlDocument, HtmlEmbeddedDocument, HtmlNode, HtmlOptions},
};
use serde_json::{Value, json};

fn snapshot(doc: &HtmlDocument) -> Value {
    fn visit(node: HtmlNode<'_>, depth: usize, rows: &mut Vec<Value>) {
        let range = node.range();
        rows.push(json!([depth, node.kind().name(), range.start, range.end]));
        for child in node.children() {
            visit(child, depth + 1, rows);
        }
    }
    let mut rows = Vec::new();
    visit(doc.root(), 0, &mut rows);
    let mounts: Vec<_> = doc
        .mounts()
        .iter()
        .map(|mount| {
            let (name, text) = match mount.document() {
                HtmlEmbeddedDocument::Css(child) => (child.root().kind().name(), child.text()),
                HtmlEmbeddedDocument::Javascript(child) => {
                    (child.root().kind().name(), child.text())
                }
                _ => panic!("unexpected mount {mount:?}"),
            };
            let range = mount.range();
            assert_eq!(doc.text().slice(range.clone()), Some(text.as_str()));
            json!([name, range.start, range.end])
        })
        .collect();
    let folds: Vec<_> = (1..=doc.text().line_count())
        .map(|number| {
            let line = doc.text().line(number).unwrap().range;
            doc.foldable(line.start, line.end)
                .map(|range| [range.start, range.end])
        })
        .collect();
    json!({"rows": rows, "mounts": mounts, "folds": folds})
}

#[test]
fn unexpected_punctuation_ends_the_opening_tag_before_following_attributes() {
    let mut failures = Vec::new();
    for line in include_str!("fixtures/html_open_tag_punctuation.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let options = HtmlOptions {
            match_closing_tags: row["matchClosingTags"].as_bool().unwrap(),
            self_closing_tags: row["selfClosingTags"].as_bool().unwrap(),
        };
        let label = format!("{} {options:?}", row["name"]);
        let source = row["source"].as_str().unwrap();
        let at = usize::try_from(row["at"].as_u64().unwrap()).unwrap();
        let removed = row["removed"].as_str().unwrap();
        let insert = row["insert"].as_str().unwrap();
        let parse = |source| HtmlDocument::parse_with_options(Text::new(source), options);
        let original = parse(source);
        assert_eq!(snapshot(&original), row["before"], "original: {label}");

        let edit = |text: &str, replace: &str| {
            ChangeSet::single(Change::new(at..at + text.len(), replace)).unwrap()
        };
        let changed = original.reparse(&edit(removed, insert)).unwrap();
        let mut broken = source.to_owned();
        broken.replace_range(at..at + removed.len(), insert);
        assert_eq!(changed.text().as_str(), broken);
        let fresh = snapshot(&parse(&broken));
        assert_eq!(snapshot(&changed), fresh, "incremental: {label}");
        if fresh != row["after"] {
            failures.push(format!(
                "{label}\nexpected {}\nactual   {fresh}",
                row["after"]
            ));
        }

        let restored = changed.reparse(&edit(insert, removed)).unwrap();
        assert_eq!(restored.text().as_str(), source);
        assert_eq!(snapshot(&restored), row["before"], "repair: {label}");
        assert_eq!(snapshot(&original), row["before"], "retained: {label}");
    }
    assert!(
        failures.is_empty(),
        "{}\n{}",
        failures.len(),
        failures.join("\n")
    );
}
