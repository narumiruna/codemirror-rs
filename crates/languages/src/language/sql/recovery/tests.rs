use serde_json::{Value, json};

use crate::{Change, ChangeSet, Text};

use super::super::{SqlDialect, SqlDocument, SqlNodeKind};

fn nodes(doc: &SqlDocument) -> Vec<Value> {
    doc.nodes()
        .map(|node| {
            let depth = std::iter::successors(node.parent(), |node| node.parent()).count();
            let range = node.range();
            assert!(doc.text().is_valid_range(range.clone()));
            json!([depth, node.kind().name(), range.start, range.end])
        })
        .collect()
}

#[test]
fn a_semicolon_in_a_closed_group_keeps_the_following_statements() {
    for row in include_str!("../../../../tests/fixtures/sql_group_semicolon.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let dialect = if row["dialect"] == "mysql" {
            SqlDialect::MySql
        } else {
            SqlDialect::StandardSql
        };
        let language = dialect.language();
        let source = row["source"].as_str().unwrap();
        let doc = language.parse(Text::new(source));
        assert!(doc.is_recovered());
        assert_eq!(json!(nodes(&doc)), row["nodes"], "{source}");

        let at = source.find(';').unwrap();
        let repair = ChangeSet::single(Change::new(at..at + 1, "")).unwrap();
        let repaired = language.reparse(&doc, &repair).unwrap();
        assert!(!repaired.is_recovered());
        assert!(repaired.reuse_stats().resumed_at <= at);
        assert_eq!(
            nodes(&repaired),
            nodes(&language.parse(repaired.text().clone()))
        );
        let reinsert = ChangeSet::single(Change::new(at..at, ";")).unwrap();
        let malformed = language.reparse(&repaired, &reinsert).unwrap();
        assert!(malformed.is_recovered());
        assert_eq!(nodes(&malformed), nodes(&doc));
    }
}

#[test]
fn leading_name_recovery_is_independent_of_padding() {
    let paths = |source: String| {
        let doc = SqlDocument::parse(Text::new(source));
        assert!(doc.is_recovered());
        doc.nodes()
            .filter(|node| node.kind() == SqlNodeKind::CompositeIdentifier)
            .count()
    };
    let input = "SELECT * FROM ..users;";
    let capped = format!("{input:width$}", width = 16 * 1024);
    assert_eq!(paths(capped.clone()), 1);
    assert_eq!(paths(capped + " "), 1);
    assert_eq!(paths("SELECT * FROM ..app.users;".into()), 2);
    assert_eq!(paths("SELECT * FROM ...users;".into()), 2);
}
