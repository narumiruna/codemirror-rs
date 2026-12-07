use codemirror_rs::{
    Change, ChangeSet, Text,
    language::sql::{
        SqlDialect, SqlDocument, SqlNamespace, SqlNodeKind, SqlSchemaCompletionSource,
        SqlSchemaConfig, schema_completion_source,
    },
};
use serde_json::{Value, json};

fn snapshot(doc: &SqlDocument, schema: &SqlSchemaCompletionSource, cursor: usize) -> Value {
    let tree: Vec<_> = doc
        .nodes()
        .map(|node| {
            let range = node.range();
            assert!(doc.text().is_valid_range(range.clone()));
            let depth = std::iter::successors(node.parent(), |node| node.parent()).count();
            json!([depth, node.kind().name(), range.start, range.end])
        })
        .collect();
    let result = schema.complete(doc, cursor, false).map(|result| {
        let options: Vec<_> = result
            .options
            .iter()
            .map(|item| (&item.label, &item.kind, &item.insert))
            .collect();
        json!([result.from, result.to, options])
    });
    json!({"result": result, "tree": tree})
}

#[test]
fn a_stray_closer_in_a_qualified_name_keeps_schema_alias_completion() {
    let namespace = SqlNamespace::Namespaces(vec![
        (
            "app.items".into(),
            SqlNamespace::Completions(vec!["name".into(), "full name".into()]),
        ),
        (
            "items".into(),
            SqlNamespace::Completions(vec!["single".into()]),
        ),
    ]);
    for line in include_str!("fixtures/sql_qualified_closer.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let dialect = SqlDialect::from_export(row["dialect"].as_str().unwrap()).unwrap();
        let language = dialect.language();
        let schema = schema_completion_source(SqlSchemaConfig {
            dialect: dialect.spec(),
            schema: Some(&namespace),
            ..Default::default()
        });
        let broken = row["broken"].as_str().unwrap();
        let edit = usize::try_from(row["edit"].as_u64().unwrap()).unwrap();
        let cursor = usize::try_from(row["cursor"].as_u64().unwrap()).unwrap();
        let closer = &broken[edit..edit + 1];
        let fixed = format!("{}{}", &broken[..edit], &broken[edit + 1..]);
        let start = language.parse(Text::new(fixed));
        assert!(!start.is_recovered(), "{name}");
        assert_eq!(snapshot(&start, &schema, cursor), row["repaired"], "{name}");
        let insert = ChangeSet::single(Change::new(edit..edit, closer)).unwrap();
        let delete = ChangeSet::single(Change::new(edit..edit + 1, "")).unwrap();
        let edited = language.reparse(&start, &insert).unwrap();
        for doc in [&edited, &language.parse(Text::new(broken))] {
            assert!(doc.is_recovered(), "{name}");
            let actual = snapshot(doc, &schema, cursor);
            assert_eq!(actual["result"], row["malformed"]["result"], "{name}");
            assert_eq!(actual["tree"], row["malformed"]["tree"], "{name}");
        }
        let repaired = language.reparse(&edited, &delete).unwrap();
        assert!(!repaired.is_recovered(), "{name}");
        assert!(repaired.reuse_stats().resumed_at <= edit, "{name}");
        assert_eq!(
            snapshot(&repaired, &schema, cursor),
            row["repaired"],
            "{name}"
        );
    }
}

#[test]
fn consecutive_closers_stay_in_the_path_regardless_of_padding() {
    let oversized = format!("{}SELECT u.na FROM app.items] AS u;", " ".repeat(16 * 1024));
    for (input, expected_errors, parent) in [
        (
            "SELECT u.na FROM app.items]} AS u;",
            2,
            SqlNodeKind::CompositeIdentifier,
        ),
        (&oversized[..], 1, SqlNodeKind::CompositeIdentifier),
    ] {
        let doc = SqlDocument::parse(Text::new(input));
        assert!(doc.is_recovered());
        let errors: Vec<_> = doc
            .nodes()
            .filter(|node| node.kind() == SqlNodeKind::Error)
            .collect();
        assert_eq!(errors.len(), expected_errors);
        assert!(
            errors
                .iter()
                .all(|node| node.parent().unwrap().kind() == parent)
        );
    }
}
