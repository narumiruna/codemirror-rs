use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        IndentOptions, StreamSettings,
        lezer::ParseError,
        sql::{
            SqlDialect, SqlDocument, SqlNamespace, SqlNodeKind, SqlSchemaCompletionSource,
            SqlSchemaConfig, schema_completion_source,
        },
    },
};
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn snapshot(doc: &SqlDocument, schema: &SqlSchemaCompletionSource, cursor: usize) -> Value {
    let tree: Vec<_> = doc
        .nodes()
        .map(|node| {
            let depth = std::iter::successors(node.parent(), |node| node.parent()).count();
            let range = node.range();
            assert!(doc.text().is_valid_range(range.clone()));
            json!([depth, node.kind().name(), range.start, range.end])
        })
        .collect();
    let lines: Vec<_> = (1..=doc.text().line_count())
        .map(|number| {
            let range = doc.text().line(number).unwrap().range;
            let indent = doc.indentation(
                range.start,
                StreamSettings::default(),
                IndentOptions::default(),
            );
            let fold = doc
                .foldable(range.start, range.end)
                .map(|r| [r.start, r.end]);
            json!([indent, fold])
        })
        .collect();
    let completion = schema.complete(doc, cursor, false).map(|result| {
        let options: Vec<_> = result
            .options
            .iter()
            .map(|item| (&item.label, &item.kind, &item.insert))
            .collect();
        json!([result.from, result.to, options])
    });
    json!({"tree": tree, "lines": lines, "completion": completion})
}

#[test]
fn a_stray_closer_inside_a_closed_group_matches_pinned_services() {
    let namespace = SqlNamespace::Namespaces(vec![(
        "users".into(),
        SqlNamespace::Completions(vec!["id".into(), "full name".into()]),
    )]);
    for line in include_str!("fixtures/sql_group_closer.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let dialect = SqlDialect::from_export(row["dialect"].as_str().unwrap()).unwrap();
        let language = dialect.language();
        let schema = schema_completion_source(SqlSchemaConfig {
            dialect: dialect.spec(),
            schema: Some(&namespace),
            ..Default::default()
        });
        let cursor = offset(&row["cursor"]);
        let at = offset(&row["editAt"]);
        let closer = row["closer"].as_str().unwrap();
        let original = language.parse(Text::new(row["beforeSource"].as_str().unwrap()));
        let insert = ChangeSet::single(Change::new(at..at, closer)).unwrap();
        let remove = ChangeSet::single(Change::new(at..at + 1, "")).unwrap();
        let edited = language.reparse(&original, &insert).unwrap();
        let fresh = language.parse(edited.text().clone());
        let repaired = language.reparse(&edited, &remove).unwrap();
        for (doc, expected, stage) in [
            (&original, &row["before"], "original"),
            (&edited, &row["after"], "edited"),
            (&fresh, &row["after"], "fresh"),
            (&repaired, &row["before"], "repaired"),
        ] {
            let actual = snapshot(doc, &schema, cursor);
            for field in ["tree", "lines", "completion"] {
                assert_eq!(actual[field], expected[field], "{name}: {stage} {field}");
            }
        }
        assert!(matches!(
            edited.parse_error(),
            Some(ParseError::UnexpectedToken { offset, .. }) if offset == at
        ));
        assert_eq!(edited.parse_error(), fresh.parse_error(), "{name}");
        assert_eq!(edited.reuse_stats(), Default::default(), "{name}");
        assert!(!original.is_recovered(), "{name}");
        assert!(!repaired.is_recovered(), "{name}");
        assert_eq!(repaired.reuse_stats(), Default::default(), "{name}");
    }
}

#[test]
fn group_closer_recovery_keeps_the_byte_cap_and_single_error_gate() {
    let source = "SELECT [(u.i] + 2) + 3]\nFROM users u;";
    let padded = format!("{source}{}", " ".repeat(16 * 1024 - source.len()));
    for (source, error_count) in [
        (padded.clone(), 1),
        (padded + " ", 3),
        ("SELECT [(u.i]] + 2) + 3]\nFROM users u;".into(), 4),
        ("SELECT (u.i] \n".into(), 2),
    ] {
        let len = source.len();
        let doc = SqlDocument::parse(Text::new(source));
        assert!(doc.is_recovered());
        let errors: Vec<_> = doc
            .nodes()
            .filter(|node| node.kind() == SqlNodeKind::Error)
            .collect();
        assert_eq!(errors.len(), error_count, "input length {len}");
        if error_count == 1 {
            assert_eq!(errors[0].parent().unwrap().kind(), SqlNodeKind::Parens);
            assert_eq!(errors[0].range(), 12..13);
        } else {
            assert!(errors.iter().any(|node| node.range().is_empty()));
        }
    }
}
