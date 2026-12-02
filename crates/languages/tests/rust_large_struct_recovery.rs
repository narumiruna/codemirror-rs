use codemirror_languages::language::{
    IndentOptions, StreamSettings, lezer::ReuseStats, rust::RustDocument,
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

#[test]
fn large_rust_documents_keep_generic_struct_fields_after_deleting_type_close() {
    for line in include_str!("fixtures/rust_large_struct_recovery.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let body = row["body"].as_str().unwrap();
        let size = usize::try_from(row["size"].as_u64().unwrap()).unwrap();
        let pad = usize::try_from(row["pad"].as_u64().unwrap()).unwrap();
        let comment = format!("/*{}*/\r\n", " ".repeat(pad));
        let full = if row["padBefore"] == true {
            comment + body
        } else {
            body.to_owned() + &comment
        };
        let at = usize::try_from(row["edit"].as_u64().unwrap()).unwrap();
        let start = RustDocument::parse(Text::new(&full));
        assert!(!start.is_recovered(), "{name}");
        check(&start, &row["before"], name);

        assert_eq!(&full[at..at + 1], ">", "{name}");
        let delete = ChangeSet::single(Change::new(at..at + 1, "")).unwrap();
        let edited = start.reparse(&delete).unwrap();
        assert_eq!(edited.text().len(), size, "{name}");
        assert!(edited.is_recovered(), "{name}");
        assert_eq!(edited.reuse_stats(), ReuseStats::default(), "{name}");
        check(&edited, &row["after"], name);
        check(
            &RustDocument::parse(edited.text().clone()),
            &row["after"],
            name,
        );

        let insert = ChangeSet::single(Change::new(at..at, ">")).unwrap();
        let repaired = edited.reparse(&insert).unwrap();
        assert_eq!(repaired.text().as_str(), full, "{name}");
        assert!(!repaired.is_recovered(), "{name}");
        assert_eq!(repaired.reuse_stats(), ReuseStats::default(), "{name}");
        check(&repaired, &row["before"], name);
    }
}

fn check(doc: &RustDocument, expected: &Value, name: &str) {
    let mut nodes = Vec::new();
    let mut stack = vec![(0, doc.root())];
    while let Some((depth, node)) = stack.pop() {
        let range = node.range();
        nodes.push(json!([
            depth,
            node.node_type().map(|row| row.term()),
            node.kind().name(),
            range.start,
            range.end
        ]));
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
