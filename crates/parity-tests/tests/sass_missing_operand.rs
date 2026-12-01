use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        IndentOptions, StreamSettings, TagModifier,
        css::CssPropertySnapshot,
        sass::{SassDialect, SassDocument, sass_completion_source_with_properties},
    },
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn check(doc: &SassDocument, row: &Value, mode: &str, failures: &mut Vec<String>) {
    let source = row["source"].as_str().unwrap();
    assert_eq!(doc.text().as_str(), source);
    let mut compare = |key: &str, actual: Value| {
        if row[key] != actual {
            failures.push(format!(
                "{} {mode} {key} ({source:?}): got {actual}, expected {}",
                row["name"], row[key]
            ));
        }
    };
    compare(
        "nodes",
        json!(
            doc.nodes()
                .map(|node| {
                    let depth =
                        std::iter::successors(node.parent(), |parent| parent.parent()).count();
                    let range = node.range();
                    (node.name(), range.start, range.end, depth)
                })
                .collect::<Vec<_>>()
        ),
    );
    compare(
        "highlights",
        json!(
            doc.highlights(0..source.len())
                .unwrap()
                .map(|span| {
                    let [tag] = span.tags else {
                        panic!("expected one Sass tag")
                    };
                    let name = match (tag.name(), tag.modifiers()) {
                        ("variableName", [TagModifier::Special]) => "variableName.special",
                        (name, []) => name,
                        (_, modifiers) => panic!("unexpected tag modifiers: {modifiers:?}"),
                    };
                    (span.range.start, span.range.end, name)
                })
                .collect::<Vec<_>>()
        ),
    );
    compare(
        "lines",
        json!(
            (1..=doc.text().line_count())
                .map(|number| {
                    let line = doc.text().line(number).unwrap().range;
                    let indent = doc.indentation(
                        line.start,
                        StreamSettings::default(),
                        IndentOptions::default(),
                    );
                    let fold = doc
                        .foldable(line.start, line.end)
                        .map(|range| [range.start, range.end]);
                    (indent, fold)
                })
                .collect::<Vec<_>>()
        ),
    );
    let pos = byte(&row["completion"][0]);
    let properties = CssPropertySnapshot::from_style_keys(["color", "width"]);
    let result =
        sass_completion_source_with_properties(doc, pos, false, &properties).map(|result| {
            let options: Vec<_> = result
                .options
                .iter()
                .map(|item| (&item.label, &item.kind))
                .collect();
            json!([pos, result.from, options])
        });
    compare("completion", json!(result));
}

#[test]
fn missing_operands_match_pinned_sass_and_scss_before_and_after_edits() {
    let mut previous = None::<SassDocument>;
    let mut failures = Vec::new();
    for row in include_str!("fixtures/sass_missing_operand.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let dialect = if row["indented"] == true {
            SassDialect::Indented
        } else {
            SassDialect::Scss
        };
        let fresh = SassDocument::parse(Text::new(row["source"].as_str().unwrap()), dialect);
        check(&fresh, &row, "fresh", &mut failures);
        previous = Some(if let Some(change) = row["change"].as_array() {
            let from = byte(&change[0]);
            let to = byte(&change[1]);
            let insert = change[2].as_str().unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            let edited = previous.unwrap().reparse(&changes).unwrap();
            if insert.is_empty() {
                assert_eq!(edited.reuse_stats(), Default::default());
            }
            check(&edited, &row, "edited", &mut failures);
            edited
        } else {
            fresh
        });
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn missing_operand_recovery_does_not_accept_other_errors_or_large_inputs() {
    let large = format!("/*{}*/\na {{ width: fn(1px + ); }}", " ".repeat(64 * 1024));
    for source in [
        "a { width: fn(1px + , 2px * ); }",
        "a { width: (1px + , 2px); }",
        "@if fn(1px + ) { a { color: red; } }",
        &large,
    ] {
        let doc = SassDocument::parse(Text::new(source), SassDialect::Scss);
        assert_eq!(doc.reuse_stats(), Default::default());
        assert!(doc.nodes().any(|node| node.is_error()));
        assert!(
            !doc.nodes().any(|node| {
                node.is_error()
                    && node
                        .parent()
                        .is_some_and(|node| node.name() == "BinaryExpression")
            }),
            "unexpected operand recovery for {} bytes: {:?}",
            source.len(),
            &source[..source.len().min(80)]
        );
    }
}
