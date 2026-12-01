use codemirror_rs::{
    Change, ChangeSet, Text,
    language::html::{HtmlDocument, HtmlNode, HtmlOptions},
};
use serde_json::{Value, json};

fn snapshot(doc: &HtmlDocument, expected: &Value) -> Value {
    fn visit(node: HtmlNode<'_>, depth: usize, rows: &mut Vec<Value>) {
        let range = node.range();
        rows.push(json!([depth, node.kind().name(), range.start, range.end]));
        for child in node.children() {
            visit(child, depth + 1, rows);
        }
    }
    let mut rows = Vec::new();
    visit(doc.root(), 0, &mut rows);
    let folds: Vec<_> = (1..=doc.text().line_count())
        .map(|number| {
            let line = doc.text().line(number).unwrap().range;
            doc.foldable(line.start, line.end)
                .map(|range| [range.start, range.end])
        })
        .collect();
    let hits: Vec<_> = expected["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|probe| {
            let at = usize::try_from(probe[0].as_u64().unwrap()).unwrap();
            doc.bracket_near(at).map(|hit| {
                json!([
                    at,
                    [hit.start.start, hit.start.end],
                    hit.end.map(|range| [range.start, range.end]),
                    hit.matched
                ])
            })
        })
        .collect();
    json!({"rows": rows, "folds": folds, "hits": hits})
}

#[test]
fn malformed_ancestor_closes_keep_the_intervening_element_open() {
    for line in include_str!("fixtures/html_ancestor_close_recovery.jsonl").lines() {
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
        let before = &row["before"];
        let after = &row["after"];
        let parse = |source| HtmlDocument::parse_with_options(Text::new(source), options);
        let original = parse(source);
        assert_eq!(snapshot(&original, before), *before, "original: {label}");

        let edit = |to, insert| ChangeSet::single(Change::new(at..to, insert)).unwrap();
        let changed = original.reparse(&edit(at + removed.len(), insert)).unwrap();
        let mut broken = source.to_owned();
        broken.replace_range(at..at + removed.len(), insert);
        assert_eq!(changed.text().as_str(), broken);
        assert_eq!(snapshot(&changed, after), *after, "changed: {label}");
        assert_eq!(snapshot(&parse(&broken), after), *after, "fresh: {label}");

        let restored = changed.reparse(&edit(at + insert.len(), removed)).unwrap();
        assert_eq!(restored.text().as_str(), source);
        assert_eq!(snapshot(&restored, before), *before, "repair: {label}");
        assert_eq!(snapshot(&original, before), *before, "retained: {label}");
    }
}
