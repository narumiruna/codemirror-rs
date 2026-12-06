use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        IndentOptions, StreamSettings,
        lezer::ParseError,
        sql::{
            SqlDialect, SqlDialectSpec, SqlDocument, SqlLanguage, SqlNamespace, SqlNodeKind,
            SqlSchemaCompletionSource, SqlSchemaConfig, schema_completion_source,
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
fn skipping_one_unrecognized_character_in_or_after_a_qualified_name_keeps_alias_completion() {
    let namespace = SqlNamespace::Namespaces(vec![
        (
            "app.users".into(),
            SqlNamespace::Completions(vec!["id".into(), "full name".into()]),
        ),
        (
            "catalog.app.users".into(),
            SqlNamespace::Completions(vec!["catalog_id".into()]),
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
    let custom_spec = SqlDialectSpec {
        operator_chars: "",
        ..SqlDialectSpec::DEFAULT
    };
    let custom = SqlLanguage::define(custom_spec);
    for line in include_str!("fixtures/sql_qualified_unknown.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let (language, spec) = match row["dialect"].as_str().unwrap() {
            "custom" => (&custom, custom_spec),
            name => {
                let dialect = SqlDialect::from_export(name).unwrap();
                (dialect.language(), dialect.spec())
            }
        };
        let schema = schema_completion_source(SqlSchemaConfig {
            dialect: spec,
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
        assert!(
            matches!(
                edited.parse_error(),
                Some(ParseError::UnexpectedToken { offset, term: None, .. }) if offset == at
            ),
            "{name}: {:?}",
            edited.parse_error()
        );
        assert_eq!(edited.parse_error(), fresh.parse_error(), "{name}");
        assert_eq!(edited.reuse_stats(), Default::default(), "{name}");
        assert!(!original.is_recovered(), "{name}");
        assert!(!repaired.is_recovered(), "{name}");
        assert_eq!(repaired.reuse_stats(), Default::default(), "{name}");
    }
}

#[test]
fn unrecognized_character_retry_keeps_the_byte_cap_and_single_scalar_gate() {
    let source = "SELECT u.i\nFROM app. _ users u;";
    let padded = format!("{source}{}", " ".repeat(16 * 1024 - source.len()));
    for (source, kept_path) in [
        (padded.clone(), true),
        (padded + " ", false),
        ("SELECT u.i\nFROM app. _ _ users u;".into(), false),
        ("SELECT u.i\nFROM app. __ users u;".into(), false),
        ("SELECT u.i\nFROM app. _;".into(), false),
    ] {
        let at = source.find('_').unwrap();
        let doc = SqlDocument::parse(Text::new(source));
        assert!(doc.is_recovered());
        let errors: Vec<_> = doc
            .nodes()
            .filter(|node| node.kind() == SqlNodeKind::Error)
            .collect();
        if kept_path {
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].range(), at..at + 1);
            assert_eq!(
                errors[0].parent().unwrap().kind(),
                SqlNodeKind::CompositeIdentifier
            );
        } else {
            assert!(errors.iter().any(|node| node.range() == (at..at)));
        }
    }
}

#[test]
fn unknown_before_a_dot_respects_the_existing_recovery_limits() {
    let source = "SELECT u.i\nFROM app _ .users u;";
    let padded = format!("{source}{}", " ".repeat(16 * 1024 - source.len()));
    for (source, parent) in [
        (padded.clone(), SqlNodeKind::CompositeIdentifier),
        (padded + " ", SqlNodeKind::Statement),
        (
            "SELECT u.i\nFROM app _ _ .users u;".into(),
            SqlNodeKind::Statement,
        ),
        ("SELECT u.i\nFROM app _ .;".into(), SqlNodeKind::Statement),
    ] {
        let at = source.find('_').unwrap();
        let doc = SqlDocument::parse(Text::new(source));
        assert!(doc.is_recovered());
        let error = doc
            .nodes()
            .find(|node| node.kind() == SqlNodeKind::Error && node.range() == (at..at + 1))
            .unwrap();
        assert_eq!(error.parent().unwrap().kind(), parent);
    }
}

#[test]
fn unknown_after_a_path_respects_the_existing_recovery_limits() {
    let source = "SELECT u.i\nFROM app.users _ u;";
    let padded = format!("{source:width$}", width = 16 * 1024);
    for (source, width, parent) in [
        (padded.clone(), 1, SqlNodeKind::CompositeIdentifier),
        (padded + " ", 1, SqlNodeKind::Statement),
        (
            "SELECT u.i\nFROM users _ u;".into(),
            1,
            SqlNodeKind::Statement,
        ),
        (
            "SELECT u.i\nFROM app.users _ _ u;".into(),
            1,
            SqlNodeKind::Statement,
        ),
        (
            "SELECT u.i\nFROM app.users __ u;".into(),
            2,
            SqlNodeKind::Statement,
        ),
    ] {
        let at = source.find('_').unwrap();
        let doc = SqlDocument::parse(Text::new(&source));
        assert!(doc.is_recovered());
        let error = doc
            .nodes()
            .find(|node| node.kind() == SqlNodeKind::Error && node.range() == (at..at + width))
            .unwrap();
        assert_eq!(
            error.parent().unwrap().kind(),
            parent,
            "{}",
            source.trim_end()
        );
    }
}
