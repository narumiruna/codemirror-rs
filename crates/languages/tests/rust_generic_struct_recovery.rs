use codemirror_languages::language::{IndentOptions, StreamSettings, rust::RustDocument};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

#[test]
fn missing_generic_close_preserves_rust_struct_fields_and_later_items() {
    for line in include_str!("fixtures/rust_generic_struct_recovery.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["full"].as_str().unwrap();
        let at = usize::try_from(row["edit"].as_u64().unwrap()).unwrap();
        let initial = RustDocument::parse(Text::new(source));
        assert!(!initial.is_recovered(), "{name}");
        check(&initial, &row["before"], name);

        let delete = ChangeSet::single(Change::new(at..at + 1, "")).unwrap();
        let edited = initial.reparse(&delete).unwrap();
        assert!(edited.is_recovered(), "{name}");
        check(&edited, &row["after"], name);
        let cold = RustDocument::parse(edited.text().clone());
        check(&cold, &row["after"], name);

        let insert = ChangeSet::single(Change::new(at..at, ">")).unwrap();
        let restored = edited.reparse(&insert).unwrap();
        assert_eq!(restored.text().as_str(), source, "{name}");
        assert!(!restored.is_recovered(), "{name}");
        check(&restored, &row["before"], name);
    }
}

fn check(doc: &RustDocument, expected: &Value, name: &str) {
    let mut nodes = Vec::new();
    let mut stack = vec![(0, doc.root())];
    while let Some((depth, node)) = stack.pop() {
        let range = node.range();
        nodes.push(json!([depth, node.kind().name(), range.start, range.end]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    assert_eq!(json!(nodes), expected["nodes"], "{name}: nodes");

    let fields: Vec<_> = doc
        .highlights(0..doc.text().len())
        .unwrap()
        .filter(|span| span.tags.iter().any(|tag| tag.name() == "propertyName"))
        .map(|span| [span.range.start, span.range.end])
        .collect();
    assert_eq!(json!(fields), expected["fields"], "{name}: fields");

    let lines: Vec<_> = (1..=doc.syntax_lines().line_count())
        .map(|i| {
            let line = doc.syntax_lines().line(i).unwrap().range;
            let fold = doc.foldable(line.start, line.end).map(|r| [r.start, r.end]);
            let indent = doc.indentation(
                line.start,
                StreamSettings::default(),
                IndentOptions::default(),
            );
            json!([indent, fold])
        })
        .collect();
    assert_eq!(json!(lines), expected["lines"], "{name}: lines");
}
