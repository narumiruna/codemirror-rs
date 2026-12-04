use codemirror_languages::language::{
    lezer::{ParseError, SyntaxTree},
    sql::{SqlDialect, SqlDialectSpec, SqlLanguage, SqlNodeKind},
};
use codemirror_state::Text;
use serde_json::{Value, json};

#[test]
fn raw_trees_and_strict_errors_match_the_pinned_dialects() {
    let custom = SqlLanguage::define(SqlDialectSpec {
        keywords: "select from kind",
        types: "kind dtype",
        builtin: "kind probe",
        operator_chars: "+-§😀",
        special_var: "@¤",
        identifier_quotes: "«",
        slash_comments: true,
        hash_comments: true,
        space_after_dashes: true,
        backslash_escapes: true,
        treat_bits_as_bytes: true,
        ..SqlDialectSpec::DEFAULT
    });
    for line in include_str!("fixtures/sql_raw_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let name = row["dialect"].as_str().unwrap();
        let dialect = if name == "Custom" {
            &custom
        } else {
            SqlDialect::from_export(name).unwrap().language()
        };
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let parsed = dialect.parse_raw_utf16(&units, strict);
            assert_eq!(
                snapshot(parsed),
                row[key],
                "{name}: {} ({key})",
                row["name"]
            );
        }
    }
}

fn snapshot(parsed: Result<SyntaxTree, ParseError>) -> Value {
    match parsed {
        Ok(tree) => {
            assert!(tree.configured_node_types().is_none());
            assert!(!tree.has_incremental_state());
            let mut pending = vec![(0, tree.root())];
            let mut nodes = Vec::new();
            while let Some((depth, node)) = pending.pop() {
                let range = node.range();
                nodes.push(json!([
                    depth,
                    node.term(),
                    node.name(),
                    range.start,
                    range.end,
                    node.is_error()
                ]));
                pending.extend(node.children().rev().map(|child| (depth + 1, child)));
            }
            json!({"nodes": nodes})
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected native parser error: {error}"),
    }
}

#[test]
fn raw_byte_and_utf16_parses_keep_their_own_comment_policy() {
    let language = SqlDialect::StandardSql.language();
    let head = "-- 😀";
    let first_line = format!("{head}\rSELECT hidden;");
    let source = format!("{first_line}\r\nSELECT visible;");
    let units: Vec<_> = source.encode_utf16().collect();
    let unit_tree = language.parse_raw_utf16(&units, true).unwrap();
    let comment = unit_tree.root().children().next().unwrap();
    assert_eq!(comment.name(), "LineComment");
    assert_eq!(comment.range(), 0..first_line.encode_utf16().count() + 1);

    let raw_byte = language.parse(Text::new(&source));
    let first = raw_byte.root().children().next().unwrap();
    assert_eq!(first.kind(), SqlNodeKind::LineComment);
    assert_eq!(first.range(), 0..head.len());

    let structured_byte = language.parse(Text::from_lines(&[&first_line, "SELECT visible;"]));
    let first = structured_byte.root().children().next().unwrap();
    assert_eq!(first.kind(), SqlNodeKind::LineComment);
    assert_eq!(first.range(), 0..first_line.len());
}

#[test]
fn raw_recovery_reports_a_native_limit_without_falling_back_to_bytes() {
    let language = SqlDialect::StandardSql.language();
    let mut source: Vec<_> = "SELECT '😀' ".encode_utf16().collect();
    let first_closer = source.len();
    source.extend([u16::from(b')'); 1024]);
    assert!(matches!(
        language.parse_raw_utf16(&source, true),
        Err(ParseError::UnexpectedToken { offset, .. }) if offset == first_closer
    ));
    assert!(matches!(
        language.parse_raw_utf16(&source, false),
        Err(ParseError::LimitExceeded { offset }) if (first_closer..source.len()).contains(&offset)
    ));
}
