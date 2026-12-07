use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        IndentOptions, StreamSettings,
        css::{
            CssDocument, CssNodeKind, CssPropertySnapshot, css_completion_source_with_properties,
        },
    },
};
use serde_json::{Value, json};

fn snapshot(doc: &CssDocument, row: &Value, properties: &CssPropertySnapshot) {
    let source = row["source"].as_str().unwrap();
    let name = row["name"].as_str().unwrap();
    assert_eq!(doc.text().as_str(), source, "source for {name}");
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let range = node.range();
            let depth = std::iter::successors(node.parent(), |parent| parent.parent()).count();
            json!([node.kind().name(), range.start, range.end, depth])
        })
        .collect();
    assert_eq!(json!(nodes), row["nodes"], "tree for {name}: {source:?}");

    let highlights: Vec<_> = doc
        .highlights(0..source.len())
        .unwrap()
        .map(|span| json!([span.range.start, span.range.end, span.tags[0].name()]))
        .collect();
    assert_eq!(
        json!(highlights),
        row["highlights"],
        "highlights for {name}"
    );

    for line in row["lines"].as_array().unwrap() {
        let [from, to] = [byte(line, 0), byte(line, 1)];
        let indent = doc.indentation(from, StreamSettings::default(), IndentOptions::default());
        let fold = doc.foldable(from, to).map(|range| [range.start, range.end]);
        assert_eq!(json!(indent), line[2], "indent at {from} for {name}");
        assert_eq!(json!(fold), line[3], "fold at {from} for {name}");
    }

    for probe in row["completions"].as_array().unwrap() {
        let pos = byte(probe, 0);
        for (index, explicit) in [false, true].into_iter().enumerate() {
            let result = css_completion_source_with_properties(doc, pos, explicit, properties).map(
                |result| {
                    let sample: Vec<_> = result
                        .options
                        .iter()
                        .take(2)
                        .map(|item| json!([item.label, item.kind, item.insert]))
                        .collect();
                    json!([result.from, result.to, result.options.len(), sample])
                },
            );
            assert_eq!(
                json!(result),
                probe[index + 1],
                "completion at {pos} for {name}"
            );
        }
    }
}

fn byte(row: &Value, index: usize) -> usize {
    row[index].as_u64().unwrap().try_into().unwrap()
}

#[test]
fn missing_operands_match_the_pinned_css_source_after_edits_and_fresh_parses() {
    let properties = CssPropertySnapshot::from_style_keys(["width", "color"]);
    let mut previous: Option<CssDocument> = None;
    for row in include_str!("fixtures/css_missing_operand.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let text = Text::new(row["source"].as_str().unwrap());
        let fresh = if row["inline"] == true {
            CssDocument::parse_styles(text)
        } else {
            CssDocument::parse(text)
        };
        snapshot(&fresh, &row, &properties);
        previous = Some(if let Some(change) = row["change"].as_array() {
            let from = change[0].as_u64().unwrap().try_into().unwrap();
            let to = change[1].as_u64().unwrap().try_into().unwrap();
            let insert = change[2].as_str().unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            let edited = previous.unwrap().reparse(&changes).unwrap();
            snapshot(&edited, &row, &properties);
            edited
        } else {
            fresh
        });
    }
}

#[test]
fn grammar_recovery_accepts_large_groups_and_multiple_missing_operands() {
    let large = format!("width: calc(1px + {})", " ".repeat(4096));
    for source in [
        large.as_str(),
        "width: calc(1px + , 2px * ); --tone: red;",
        "width: calc(1px + ; --tone: red;",
    ] {
        let doc = CssDocument::parse_styles(Text::new(source));
        assert!(
            doc.nodes()
                .any(|node| node.kind() == CssNodeKind::BinaryExpression),
            "missing binary expression for {source:?}"
        );
        if let Some(at) = source.find("--tone") {
            assert!(doc.nodes().any(|node| {
                node.kind() == CssNodeKind::VariableName && node.range().start == at
            }));
        }
    }
}
