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

fn snapshot(doc: &SqlDocument, schema: &SqlSchemaCompletionSource, cursors: &[usize]) -> Value {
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
            let line = doc.text().line(number).unwrap().range;
            let indent = doc.indentation(
                line.start,
                StreamSettings::default(),
                IndentOptions::default(),
            );
            let fold = doc.foldable(line.start, line.end).map(|r| [r.start, r.end]);
            json!([indent, fold])
        })
        .collect();
    let completion: Vec<_> = cursors
        .iter()
        .map(|&position| {
            schema.complete(doc, position, false).map(|result| {
                let options: Vec<_> = result
                    .options
                    .iter()
                    .map(|item| (&item.label, &item.kind, &item.insert))
                    .collect();
                json!([result.from, result.to, options])
            })
        })
        .collect();
    json!({"tree": tree, "lines": lines, "completion": completion})
}

#[test]
fn one_stray_opener_in_a_qualified_name_keeps_alias_completion_through_edits() {
    let namespace = SqlNamespace::Namespaces(vec![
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
    for line in include_str!("fixtures/sql_qualified_opener.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let dialect = SqlDialect::from_export(row["dialect"].as_str().unwrap()).unwrap();
        let language = dialect.language();
        let schema = schema_completion_source(SqlSchemaConfig {
            dialect: dialect.spec(),
            schema: Some(&namespace),
            ..Default::default()
        });
        let cursors: Vec<_> = row["cursors"]
            .as_array()
            .unwrap()
            .iter()
            .map(offset)
            .collect();
        let at = offset(&row["editAt"]);
        let insert = row["insert"].as_str().unwrap();
        let end = at + insert.len();
        let after_cursors: Vec<_> = cursors
            .iter()
            .map(|&pos| if pos > at { pos + insert.len() } else { pos })
            .collect();
        let original = language.parse(Text::new(row["beforeSource"].as_str().unwrap()));
        let add = ChangeSet::single(Change::new(at..at, insert)).unwrap();
        let remove = ChangeSet::single(Change::new(at..end, "")).unwrap();
        let edited = language.reparse(&original, &add).unwrap();
        let fresh = language.parse(edited.text().clone());
        let repaired = language.reparse(&edited, &remove).unwrap();
        for (doc, expected, stage, cursors) in [
            (&original, &row["before"], "original", &cursors),
            (&edited, &row["after"], "edited", &after_cursors),
            (&fresh, &row["after"], "fresh", &after_cursors),
            (&repaired, &row["before"], "repaired", &cursors),
        ] {
            let actual = snapshot(doc, &schema, cursors);
            for field in ["completion", "tree", "lines"] {
                assert_eq!(actual[field], expected[field], "{name}: {stage} {field}");
            }
        }
        let opener = match insert {
            "(" => SqlNodeKind::OpenParen,
            "{" => SqlNodeKind::OpenBrace,
            "[" => SqlNodeKind::OpenBracket,
            _ => unreachable!(),
        };
        assert!(
            matches!(edited.parse_error(), Some(ParseError::UnexpectedToken {
            offset, term: Some(term), ..
        }) if offset == at && term == opener as u16),
            "{name}: {:?}",
            edited.parse_error()
        );
        assert_eq!(edited.parse_error(), fresh.parse_error(), "{name}");
        assert_eq!(edited.reuse_stats(), Default::default(), "{name}");
        assert!(!original.is_recovered(), "{name}");
        assert!(!repaired.is_recovered(), "{name}");
    }
}

#[test]
fn opener_retry_requires_one_error_a_name_component_and_the_byte_cap() {
    let source = "SELECT u.i\nFROM app. ( users u;";
    let padded = format!("{source}{}", " ".repeat(16 * 1024 - source.len()));
    for (source, kept_path) in [
        (padded.clone(), true),
        (padded + " ", false),
        ("SELECT u.i\nFROM app. ( ( users u;".into(), false),
        ("SELECT u.i\nFROM app. ( ;".into(), false),
    ] {
        let at = source.find('(').unwrap();
        let doc = SqlDocument::parse(Text::new(source));
        assert!(doc.is_recovered());
        let open = doc
            .nodes()
            .find(|node| node.range() == (at..at + 1) && node.kind() == SqlNodeKind::OpenParen)
            .unwrap();
        assert_eq!(
            open.parent().unwrap().kind(),
            if kept_path {
                SqlNodeKind::Error
            } else {
                SqlNodeKind::Parens
            }
        );
    }

    let quoted =
        SqlDocument::parse_with_dialect(Text::new("SELECT [app].[users];"), SqlDialect::MsSql);
    assert!(!quoted.is_recovered());
    assert_eq!(
        quoted
            .nodes()
            .filter(|node| node.kind() == SqlNodeKind::QuotedIdentifier)
            .count(),
        2
    );
}
