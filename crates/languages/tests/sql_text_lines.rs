use std::sync::OnceLock;

use codemirror_languages::{
    language::{
        fold::foldable_in_state,
        lezer::{LanguageFacet, ParseError},
        sql::{SqlDialect, SqlDocument, SqlNodeKind},
    },
    language_data::{
        NativeLanguage, NativeLanguageSupport, NativeSyntax, SqlCompletionSource,
        attached_language_snapshot,
    },
};
use codemirror_state::{Assoc, Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, Text};
use serde_json::{Value, json};

fn stock_state(row: &Value) -> EditorState {
    static CACHE: OnceLock<(Extension, LanguageFacet)> = OnceLock::new();
    let dialect = SqlDialect::from_export(row["dialect"].as_str().unwrap()).unwrap();
    let support = NativeLanguageSupport::for_catalog(NativeLanguage::Sql(dialect), &CACHE);
    let mut extensions = vec![support.extension().unwrap()];
    if let Some(separator) = row["separator"].as_str() {
        extensions.push(LINE_SEPARATOR.of(separator.into()));
    }
    let text = if let Some(source) = row["raw"].as_str() {
        Text::new(source)
    } else {
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let text = Text::from_lines(&lines);
        if let Some(tail) = row["rawTail"].as_str() {
            text.append_text(&Text::new(tail)).unwrap()
        } else {
            text
        }
    };
    EditorState::create_from_text(text, None, Extension::group(extensions)).unwrap()
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/sql_text_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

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
fn stock_sql_comments_and_completion_match_the_pinned_editor() {
    for row in rows() {
        let state = stock_state(&row);
        let snapshot = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Sql(doc) = snapshot.syntax() else {
            panic!("expected stock SQL attachment");
        };
        assert_eq!(doc.text(), state.text());
        assert_eq!(json!(tree(doc)), row["tree"], "{}", row["name"]);
        if row["name"] == "standard-incomplete-ddl" {
            assert!(
                matches!(doc.parse_error(), Some(ParseError::UnexpectedToken { offset, .. })
                if offset == state.text().len())
            );
        }
        if let Some(expected) = row["completion"].as_array() {
            let pos: usize = serde_json::from_value(expected[0].clone()).unwrap();
            let sources: Vec<SqlCompletionSource> =
                state.language_data_at("autocomplete", pos, Assoc::Before);
            let [source] = sources.as_slice() else {
                panic!("expected one stock SQL source");
            };
            let result = source(&state, pos, true).map(|r| (r.from, r.options.len()));
            assert_eq!(json!(result), expected[1], "{}", row["name"]);
        }
    }
}

#[test]
fn stock_sql_statement_fold_windows_match_the_pinned_editor() {
    for row in rows() {
        let state = stock_state(&row);
        for (i, query) in row["folds"].as_array().unwrap().iter().enumerate() {
            let (start, end, expected): (usize, usize, Option<[usize; 2]>) =
                serde_json::from_value(query.clone()).unwrap();
            if let Some(line) = state.text().line(i + 1) {
                assert_eq!(line.range, start..end, "{}", row["name"]);
            }
            let found = foldable_in_state(&state, start, end).map(|r| [r.start, r.end]);
            assert_eq!(found, expected, "{} at {start}..{end}", row["name"]);
        }
    }
}

#[test]
fn reparsing_structured_sql_keeps_original_ranges_and_prefix_checkpoints() {
    let language = SqlDialect::StandardSql.language();
    let prefix = "SELECT 1;\r\n".repeat(192);
    let mixed = Text::new(&prefix)
        .append_text(&Text::from_lines(&["-- note😀\r", "SELECT 2;"]))
        .unwrap();
    let lf = mixed.line(193).unwrap().range.end;
    let deletion = ChangeSet::single(Change::new(lf..lf + 1, "")).unwrap();
    let doc = language.parse(mixed);
    let edited = language.reparse(&doc, &deletion).unwrap();
    assert!(!edited.is_recovered());
    let resumed = edited.reuse_stats().resumed_at;
    assert!(resumed > prefix.len() / 2);
    assert!(!edited.text().splits_raw_crlf(resumed));
    assert_eq!(tree(&edited), tree(&language.parse(edited.text().clone())));
    let comment = edited
        .nodes()
        .find(|node| node.kind() == SqlNodeKind::LineComment)
        .unwrap();
    assert_eq!(comment.range(), prefix.len()..edited.text().len());
}
