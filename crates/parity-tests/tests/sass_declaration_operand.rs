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

fn snapshot(doc: &SassDocument, position: usize, properties: &CssPropertySnapshot) -> Value {
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let depth = std::iter::successors(node.parent(), |parent| parent.parent()).count();
            let range = node.range();
            (node.name(), range.start, range.end, depth)
        })
        .collect();
    let highlights: Vec<_> = doc
        .highlights(0..doc.text().len())
        .unwrap()
        .map(|span| {
            let [tag] = span.tags else {
                panic!("expected one Sass tag");
            };
            let name = match (tag.name(), tag.modifiers()) {
                ("variableName", [TagModifier::Special]) => "variableName.special",
                (name, []) => name,
                (_, modifiers) => panic!("unexpected tag modifiers: {modifiers:?}"),
            };
            (span.range.start, span.range.end, name)
        })
        .collect();
    let lines: Vec<_> = (1..=doc.text().line_count())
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
        .collect();
    let completion =
        sass_completion_source_with_properties(doc, position, false, properties).map(|result| {
            let options: Vec<_> = result
                .options
                .iter()
                .map(|item| (&item.label, &item.kind))
                .collect();
            json!([position, result.from, options])
        });
    json!({"nodes": nodes, "highlights": highlights, "lines": lines, "completion": completion})
}

#[test]
fn missing_declaration_operand_retains_syntax_and_services_after_boundary() {
    let mut rows = include_str!("fixtures/sass_declaration_operand.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = rows.next().unwrap();
    let properties = CssPropertySnapshot::from_style_keys(
        meta["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|key| key.as_str().unwrap()),
    );
    let mut previous = None::<SassDocument>;
    for row in rows {
        let source = row["source"].as_str().unwrap();
        let dialect = if row["indented"] == true {
            SassDialect::Indented
        } else {
            SassDialect::Scss
        };
        let fresh = SassDocument::parse(Text::new(source), dialect);
        let check = |doc: &SassDocument, mode| {
            assert_eq!(doc.text().as_str(), source);
            let result = snapshot(doc, byte(&row["completion"][0]), &properties);
            for key in ["nodes", "highlights", "lines", "completion"] {
                assert_eq!(
                    result[key], row[key],
                    "{} {} {mode} {key}",
                    row["name"], row["step"]
                );
            }
            if row["step"] == "missing operand" {
                assert_eq!(doc.reuse_stats(), Default::default());
            }
        };
        check(&fresh, "fresh");
        previous = Some(if let Some(change) = row["change"].as_array() {
            let from = byte(&change[0]);
            let to = byte(&change[1]);
            let insert = change[2].as_str().unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            let edited = previous.unwrap().reparse(&changes).unwrap();
            check(&edited, "edited");
            edited
        } else {
            fresh
        });
    }
}

#[test]
fn declaration_operand_recovery_keeps_conservative_limits() {
    let large = format!("/*{}*/\na {{ width: 1px + ; }}", " ".repeat(64 * 1024));
    for source in [
        "a { width: 1px + ; height: 1px * ; }",
        "a { width: (1px + ; }",
        "@if 1px + { a { color: red; } }",
        &large,
    ] {
        let doc = SassDocument::parse(Text::new(source), SassDialect::Scss);
        assert!(doc.nodes().any(|node| node.is_error()));
        assert!(!doc.nodes().any(|node| {
            node.is_error()
                && node
                    .parent()
                    .is_some_and(|node| node.name() == "BinaryExpression")
        }));
    }
}
