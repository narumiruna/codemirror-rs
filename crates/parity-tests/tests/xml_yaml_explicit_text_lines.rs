use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, Text, Transaction,
    language::{
        IndentOptions,
        fold::foldable_in_state,
        get_indentation,
        lezer::{INDENT, LrIndentStrategy},
        yaml::{YamlDocument, YamlNode},
    },
    language_data::{NativeSyntax, attached_language_snapshot, xml_language, yaml_language},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/xml_yaml_explicit_text_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn check(state: &EditorState, expected: &Value, label: &str) {
    let syntax = attached_language_snapshot(state).unwrap();
    let nodes = match syntax.syntax() {
        NativeSyntax::Xml(doc) => doc
            .nodes()
            .map(|node| {
                let depth = std::iter::successors(node.parent(), |parent| parent.parent()).count();
                let ty = node.node_type().unwrap();
                let range = node.range();
                json!([depth, ty.term(), ty.name(), range.start, range.end])
            })
            .collect::<Vec<_>>(),
        NativeSyntax::Yaml(doc) => {
            fn collect(doc: &YamlDocument, node: &YamlNode, depth: usize, rows: &mut Vec<Value>) {
                let ty = doc.node_type(node.term().unwrap()).unwrap();
                let range = node.range();
                rows.push(json!([depth, ty.term(), ty.name(), range.start, range.end]));
                for child in node.children() {
                    collect(doc, child, depth + 1, rows);
                }
            }
            let mut rows = Vec::new();
            collect(doc, doc.root(), 0, &mut rows);
            rows
        }
        _ => unreachable!(),
    };
    assert_eq!(json!(nodes), expected["nodes"], "{label}: syntax tree");
    let lines = syntax.syntax().syntax_lines().unwrap();
    let ranges: Vec<_> = (1..=lines.line_count())
        .map(|number| {
            let line = lines.line(number).unwrap();
            json!([line.range.start, line.range.end, line.text])
        })
        .collect();
    let expected_ranges: Vec<_> = expected["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| json!([line[0], line[1], line[2]]))
        .collect();
    assert_eq!(ranges, expected_ranges, "{label}: line boundaries");
    for line in expected["lines"].as_array().unwrap() {
        let from = line[0].as_u64().unwrap() as usize;
        let to = line[1].as_u64().unwrap() as usize;
        let indent = |at| get_indentation(state, at, IndentOptions::default(), None).unwrap();
        assert_eq!(json!(indent(from)), line[3], "{label}: indent at {from}");
        assert_eq!(json!(indent(to)), line[4], "{label}: indent at {to}");
        assert_eq!(
            json!(foldable_in_state(state, from, to).map(|r| [r.start, r.end])),
            line[5],
            "{label}: fold at {from}..{to}"
        );
    }
}

fn run_cases(language: &str, configured: bool, extension: impl Fn(bool) -> Extension) {
    for row in
        fixtures().filter(|row| row["language"] == language && row["configured"] == configured)
    {
        let name = row["name"].as_str().unwrap();
        let lines: Vec<&str> = row["source"]
            .as_array()
            .unwrap()
            .iter()
            .map(|text| text.as_str().unwrap())
            .collect();
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        for strict in [false, true] {
            let extension = extension(strict);
            let mut state = match row["separator"].as_str() {
                Some(separator) => {
                    EditorState::with_line_separator(lines.join(separator), separator, extension)
                        .unwrap()
                }
                None => EditorState::create_from_text(Text::from_lines(&lines), None, extension)
                    .unwrap(),
            };
            let retained = state.clone();
            let label = format!("{name}, strict={strict}");
            check(&state, &row["before"], &label);
            let change = ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap();
            state.update(Transaction::new(change)).unwrap();
            check(&state, &row["after"], &label);
            check(&retained, &row["before"], &label);
        }
    }
}

#[test]
fn xml_uses_stored_text_lines() {
    run_cases("xml", false, |strict| {
        xml_language().configure(Some(strict), None).extension()
    });
}

#[test]
fn yaml_uses_stored_text_lines() {
    run_cases("yaml", false, |strict| {
        yaml_language().configure(Some(strict), None).extension()
    });
}

#[test]
fn yaml_configured_indent_accepts_a_stored_line_end_after_cr() {
    let indent: LrIndentStrategy = Arc::new(|cx| {
        Some(
            cx.line_context()
                .line_indent(cx.node().range().start, Assoc::After)?
                + 11,
        )
    });
    let language = yaml_language().with_node_props(&[
        INDENT.add(move |row| (row.name() == "Stream").then(|| Some(indent.clone())))
    ]);
    run_cases("yaml", true, |strict| {
        language.configure(Some(strict), None).extension()
    });
}
