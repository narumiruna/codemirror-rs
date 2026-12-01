use serde_json::{Value, json};

use crate::{Change, ChangeSet, Text};

use super::super::{
    SqlDialect, SqlDocument, SqlNamespace, SqlNodeKind, SqlSchemaConfig, keyword_completion_source,
    schema_completion_source,
};

fn tree(doc: &SqlDocument) -> Vec<Value> {
    doc.nodes()
        .map(|node| {
            let range = node.range();
            assert!(doc.text().is_valid_range(range.clone()));
            let depth = std::iter::successors(node.parent(), |node| node.parent()).count();
            json!([node.kind().name(), range.start, range.end, depth])
        })
        .collect()
}

#[test]
fn line_comments_match_pinned_editor_syntax_and_completion() {
    let columns = SqlNamespace::Completions(vec!["usr_id".into(), "user name".into()]);
    let schema = SqlNamespace::Namespaces(vec![
        ("users".into(), columns.clone()),
        ("acct.users".into(), columns),
    ]);
    for line in include_str!("../../../../tests/fixtures/sql_line_comments.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let dialect = SqlDialect::from_export(row["dialect"].as_str().unwrap()).unwrap();
        let doc = dialect.language().parse(Text::new(source));
        assert_eq!(json!(tree(&doc)), row["tree"], "{name}");
        assert_eq!(
            doc.is_recovered(),
            name == "standard-incomplete-ddl",
            "{name}"
        );

        let schema = schema_completion_source(SqlSchemaConfig {
            dialect: dialect.spec(),
            schema: Some(&schema),
            ..Default::default()
        });
        let keywords = keyword_completion_source(dialect.language(), false);
        for probe in row["probes"].as_array().unwrap() {
            let pos = usize::try_from(probe[0].as_u64().unwrap()).unwrap();
            let schema_result = schema.complete(&doc, pos, false).map(|r| {
                let options: Vec<_> = r
                    .options
                    .iter()
                    .map(|o| json!([o.label, o.kind, o.insert]))
                    .collect();
                json!([r.from, r.to, options])
            });
            let keyword_result = keywords
                .complete(&doc, pos, false)
                .map(|r| json!([r.from, r.to, r.options.len()]));
            assert_eq!(
                json!([pos, schema_result, keyword_result]),
                *probe,
                "{name}"
            );
        }
        for pos in [source.find('😀').unwrap() + 1, source.len() + 1] {
            assert!(schema.complete(&doc, pos, true).is_none(), "{name}");
            assert!(keywords.complete(&doc, pos, true).is_none(), "{name}");
        }
    }
}

#[test]
fn editing_a_comment_line_break_keeps_strict_prefix_reuse_and_fresh_ranges() {
    let language = SqlDialect::StandardSql.language();
    let prefix = "SELECT 1;\r\n".repeat(192);
    let head = format!("{prefix}-- note😀");
    let boundary = head.len();
    let tail = "SELECT 2;";
    let comment_range = |doc: &SqlDocument| {
        doc.nodes()
            .find(|n| n.kind() == SqlNodeKind::LineComment)
            .unwrap()
            .range()
    };
    let edit = |end, insert| ChangeSet::single(Change::new(boundary..end, insert)).unwrap();
    for separator in ["\r", "\r\n"] {
        let original = language.parse(Text::new(format!("{head}{separator}{tail}")));
        assert_eq!(comment_range(&original), prefix.len()..boundary);
        let joined = language
            .reparse(&original, &edit(boundary + separator.len(), ""))
            .unwrap();
        assert_eq!(comment_range(&joined), prefix.len()..joined.text().len());
        let repaired = language
            .reparse(&joined, &edit(boundary, separator))
            .unwrap();
        assert_eq!(repaired.text(), original.text());
        for doc in [&joined, &repaired] {
            assert!(!doc.is_recovered());
            assert!(doc.reuse_stats().resumed_at > prefix.len() / 2);
            assert_eq!(tree(doc), tree(&language.parse(doc.text().clone())));
        }
    }
}
