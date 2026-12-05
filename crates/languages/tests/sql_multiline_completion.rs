use codemirror_languages::language::sql::{
    SqlDialect, SqlNamespace, SqlSchemaConfig, SqlSchemaOption, schema_completion_source,
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

#[test]
fn multiline_schema_completion_matches_the_pinned_source_after_edits() {
    for line in include_str!("fixtures/sql_multiline_completion.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let dialect = SqlDialect::from_export(row["dialect"].as_str().unwrap()).unwrap();
        let language = dialect.language();
        let schema_entries: Vec<(String, Vec<String>)> =
            serde_json::from_value(row["schema"].clone()).unwrap();
        let schema = SqlNamespace::Namespaces(
            schema_entries
                .into_iter()
                .map(|(name, columns)| {
                    let options = columns.into_iter().map(SqlSchemaOption::Name).collect();
                    (name, SqlNamespace::Completions(options))
                })
                .collect(),
        );
        let source = schema_completion_source(SqlSchemaConfig {
            dialect: dialect.spec(),
            schema: Some(&schema),
            ..Default::default()
        });
        let text = if let Some(raw) = row["raw"].as_str() {
            Text::new(raw)
        } else {
            let lines: Vec<_> = row["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|line| line.as_str().unwrap())
                .collect();
            Text::from_lines(&lines)
        };
        let mut doc = language.parse(text);
        for step in row["steps"].as_array().unwrap() {
            if let Some(edit) = step.get("edit") {
                let (from, to, insert): (usize, usize, String) =
                    serde_json::from_value(edit.clone()).unwrap();
                let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
                doc = language.reparse(&doc, &changes).unwrap();
            }
            assert!(!doc.is_recovered(), "{dialect:?}: {:?}", doc.parse_error());
            for query in step["queries"].as_array().unwrap() {
                let position: usize = serde_json::from_value(query[0].clone()).unwrap();
                let result = source.complete(&doc, position, false).map(|result| {
                    let options: Vec<_> = result
                        .options
                        .iter()
                        .map(|item| (&item.label, &item.kind, &item.insert))
                        .collect();
                    json!([position, result.from, result.to, options])
                });
                assert_eq!(
                    json!(result),
                    *query,
                    "{dialect:?}: {:?}",
                    doc.text().as_str()
                );
            }
        }
    }
}
