use codemirror_languages::language::{
    lezer::ParseError,
    sql::{
        SqlDialect, SqlDocument, SqlNamespace, SqlNodeKind, SqlSchemaConfig,
        schema_completion_source,
    },
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

#[test]
fn alias_columns_and_tree_match_the_pin_at_a_dangling_qualifier() {
    let schema = SqlNamespace::Namespaces(vec![
        (
            "app.users".into(),
            SqlNamespace::Completions(vec!["id".into(), "full name".into()]),
        ),
        (
            "users".into(),
            SqlNamespace::Completions(vec!["wrong_id".into()]),
        ),
        (
            "other".into(),
            SqlNamespace::Completions(vec!["other_id".into()]),
        ),
    ]);
    for line in include_str!("fixtures/sql_dangling_qualifier.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let dialect = SqlDialect::from_export(row["dialect"].as_str().unwrap()).unwrap();
        let language = dialect.language();
        let complete = schema_completion_source(SqlSchemaConfig {
            dialect: dialect.spec(),
            schema: Some(&schema),
            ..Default::default()
        });
        let source = row["source"].as_str().unwrap();
        let doc = language.parse(Text::new(source));
        let before_name = row["probes"][0][0].as_u64().unwrap() as usize;
        let add_name = ChangeSet::single(Change::new(before_name..before_name, "id")).unwrap();
        let drop_name = ChangeSet::single(Change::new(before_name..before_name + 2, "")).unwrap();
        let with_name = language.reparse(&doc, &add_name).unwrap();
        let edited = language.reparse(&with_name, &drop_name).unwrap();
        for doc in [&doc, &edited] {
            assert_eq!(doc.text().as_str(), source, "{name}");
            assert_eq!(doc.reuse_stats(), Default::default(), "{name}");
            let nodes: Vec<_> = doc
                .nodes()
                .map(|node| {
                    let range = node.range();
                    assert!(doc.text().is_valid_range(range.clone()), "{name}");
                    let depth = std::iter::successors(node.parent(), |node| node.parent()).count();
                    json!([node.kind().name(), range.start, range.end, depth])
                })
                .collect();
            assert_eq!(json!(nodes), row["tree"], "{name}");
            let first_error = nodes.iter().find(|node| node[0] == "⚠").unwrap();
            assert!(
                matches!(doc.parse_error(), Some(ParseError::UnexpectedToken { offset, .. })
                if json!(offset) == first_error[1]),
                "{name}"
            );
            for probe in row["probes"].as_array().unwrap() {
                let pos = probe[0].as_u64().unwrap() as usize;
                let result = complete.complete(doc, pos, false).unwrap();
                let options: Vec<_> = result
                    .options
                    .iter()
                    .map(|item| (&item.label, &item.kind, &item.insert))
                    .collect();
                assert_eq!(
                    json!([pos, result.from, result.to, options]),
                    *probe,
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn dangling_qualifier_retry_still_requires_one_eligible_deletion_and_the_byte_cap() {
    let source = "SELECT u. FROM app. _ users u;";
    let padded = format!("{source:width$}", width = 16 * 1024);
    for (source, uses_retry) in [
        (padded.clone(), true),
        (padded + " ", false),
        ("SELECT u. + 1 FROM app. _ users u;".into(), false),
        ("SELECT u. ** FROM app. _ users u;".into(), false),
        ("SELECT u. FROM app. _ _ users u;".into(), false),
        ("SELECT u. FROM app. _ users u WHERE (x;".into(), false),
    ] {
        let at = source.find('_').unwrap();
        let doc = SqlDocument::parse(Text::new(&source));
        let deletion = doc
            .nodes()
            .find(|node| node.kind() == SqlNodeKind::Error && node.range() == (at..at + 1))
            .unwrap();
        assert_eq!(
            deletion.parent().unwrap().kind() == SqlNodeKind::CompositeIdentifier,
            uses_retry,
            "{}",
            source.trim_end()
        );
    }
}
