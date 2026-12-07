use codemirror_languages::language::markdown::{
    MarkdownDocument, MarkdownNode, MarkdownSyntaxSource, MarkdownUnitNode, MarkdownUnitSyntax,
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn capture(doc: &MarkdownDocument) -> Value {
    fn visit(node: &MarkdownNode, depth: usize, rows: &mut Vec<Value>) {
        let range = node.range();
        rows.push(json!([depth, node.kind().name(), range.start, range.end]));
        for child in node.children() {
            visit(child, depth + 1, rows);
        }
    }
    let mut nodes = vec![];
    visit(doc.root(), 0, &mut nodes);
    let folds: Vec<_> = (1..=doc.text().line_count())
        .map(|i| {
            let line = doc.text().line(i).unwrap();
            doc.foldable(line.range.start, line.range.end)
                .map(|r| [r.start, r.end])
        })
        .collect();
    json!({"nodes": nodes, "folds": folds})
}

fn unit_nodes(source: &Text) -> Value {
    // Keep the editor's logical lines and map UTF-16 spans back to the same
    // original byte offsets as the pinned replay, including both CRLF bytes.
    let mut offsets = Vec::new();
    let mut lines = Vec::new();
    for number in 1..=source.line_count() {
        let line = source.line(number).unwrap();
        for (byte, ch) in line.text.char_indices() {
            offsets.push(Some(line.range.start + byte));
            if ch.len_utf16() == 2 {
                offsets.push(None);
            }
        }
        offsets.push(Some(line.range.end));
        lines.push(line.text.encode_utf16().collect::<Vec<_>>());
    }
    let text = codemirror_state::utf16::Text::from_lines(
        &lines.iter().map(Vec::as_slice).collect::<Vec<_>>(),
    )
    .unwrap();
    let syntax = MarkdownUnitSyntax::parse(MarkdownSyntaxSource::Stored(text)).unwrap();
    fn visit(
        node: MarkdownUnitNode<'_>,
        depth: usize,
        offsets: &[Option<usize>],
        rows: &mut Vec<Value>,
    ) {
        let r = node.range();
        rows.push(json!([
            depth,
            node.kind().name(),
            offsets[r.start].unwrap(),
            offsets[r.end].unwrap()
        ]));
        for child in node.children() {
            visit(child, depth + 1, offsets, rows);
        }
    }
    let mut nodes = vec![];
    visit(syntax.root(), 0, &offsets, &mut nodes);
    json!(nodes)
}

#[test]
fn leaf_blocks_and_folds_match_before_and_after_edits() {
    let mut failures = vec![];
    for line in include_str!("fixtures/markdown_leaf_recovery.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["source"].as_str().unwrap();
        let doc = MarkdownDocument::parse(Text::new(source));
        let find = row["find"].as_str().unwrap();
        let at = source.find(find).unwrap();
        let changes = ChangeSet::single(Change::new(
            at..at + find.len(),
            row["insert"].as_str().unwrap(),
        ))
        .unwrap();
        let edited = doc.reparse(&changes).unwrap();
        assert_eq!(
            edited.root(),
            MarkdownDocument::parse(edited.text().clone()).root()
        );
        for (phase, doc) in [("before", &doc), ("after", &edited)] {
            assert_eq!(
                unit_nodes(doc.text()),
                row[phase]["nodes"],
                "{phase}: {source:?}, UTF-16"
            );
            let actual = capture(doc);
            if actual != row[phase] {
                failures.push(format!(
                    "{source:?} {phase}\n got {actual}\n pin {}",
                    row[phase]
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
