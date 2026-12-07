use codemirror_languages::language::sql::{
    SqlDialect, SqlDocument, SqlNamespace, SqlSchemaCompletionSource, SqlSchemaConfig,
    schema_completion_source,
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn check(doc: &SqlDocument, expected: &Value, schema: &SqlSchemaCompletionSource) {
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let span = node.range();
            let depth = std::iter::successors(node.parent(), |n| n.parent()).count();
            json!([depth, node.kind().name(), span.start, span.end])
        })
        .collect();
    assert_eq!(json!(nodes), expected["nodes"], "{}", doc.text().as_str());
    for probe in expected["probes"].as_array().unwrap() {
        let pos = probe[0].as_u64().unwrap() as usize;
        let actual = schema.complete(doc, pos, false).map(|result| {
            let options: Vec<_> = result
                .options
                .iter()
                .map(|item| (&item.label, &item.kind, &item.insert))
                .collect();
            json!([result.from, result.to, options])
        });
        assert_eq!(json!(actual), probe[1], "{} at {pos}", doc.text().as_str());
    }
}

#[test]
fn multiple_recovery_steps_preserve_the_pinned_tree_and_scoped_completions() {
    let namespace = SqlNamespace::Namespaces(vec![
        (
            "app.users".into(),
            SqlNamespace::Completions(vec!["id".into(), "full name".into()]),
        ),
        (
            "users".into(),
            SqlNamespace::Completions(vec!["root_id".into()]),
        ),
        (
            "other".into(),
            SqlNamespace::Completions(vec!["other_id".into()]),
        ),
    ]);
    for row in include_str!("fixtures/sql_recovery_paths.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let dialect = SqlDialect::from_export(row["dialect"].as_str().unwrap()).unwrap();
        let language = dialect.language();
        let schema = schema_completion_source(SqlSchemaConfig {
            dialect: dialect.spec(),
            schema: Some(&namespace),
            ..Default::default()
        });
        let original = language.parse(Text::new(row["initial"].as_str().unwrap()));
        check(&original, &row["before"], &schema);
        let at = row["at"].as_u64().unwrap() as usize;
        let fixed = row["fixed"].as_str().unwrap();
        let broken = row["broken"].as_str().unwrap();
        let edit =
            |from: &str, to: &str| ChangeSet::single(Change::new(at..at + from.len(), to)).unwrap();
        let changed = language.reparse(&original, &edit(fixed, broken)).unwrap();
        check(&changed, &row["after"], &schema);
        check(
            &language.parse(changed.text().clone()),
            &row["after"],
            &schema,
        );
        let restored = language.reparse(&changed, &edit(broken, fixed)).unwrap();
        check(&restored, &row["before"], &schema);
    }
}
