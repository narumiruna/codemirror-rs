use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::completion_sources_at;
use codemirror_languages::language::{
    css::{
        CssTop, css_language, css_syntax_utf16, parse_raw_utf16,
        utf16::{css_completion_source, css_completion_support},
    },
    lezer::{ParseError, SyntaxTree},
};
use codemirror_state::utf16::{EditorSelection, EditorState, Extension, Text, TextInput};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = (Value, CssTop, Vec<u16>)> {
    include_str!("fixtures/css_nested_rules_utf16.jsonl")
        .lines()
        .skip(1)
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            let top = match row["top"].as_str().unwrap() {
                "StyleSheet" => CssTop::Sheet,
                "Styles" => CssTop::Styles,
                name => panic!("unexpected CSS top: {name}"),
            };
            let units = serde_json::from_value(row["units"].clone()).unwrap();
            (row, top, units)
        })
}

fn snapshot(tree: &SyntaxTree) -> Value {
    let mut nodes = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        nodes.push((depth, node.term(), range.start, range.end));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(nodes)
}

#[test]
fn nested_pseudo_rules_match_pinned_strict_grammar() {
    for (row, top, units) in fixtures() {
        let name = row["name"].as_str().unwrap();
        let actual = match parse_raw_utf16(top, &units, true) {
            Ok(tree) => snapshot(&tree),
            Err(ParseError::UnexpectedToken { offset, .. }) => json!(offset),
            Err(error) => panic!("{name}: {error}"),
        };
        assert_eq!(actual, row["strict"], "{name}");
    }
}

#[test]
fn published_nested_rules_keep_lossless_variable_completion() {
    for (row, top, units) in fixtures() {
        let name = row["name"].as_str().unwrap();
        let language = css_language().configure(Some(top), None);
        let text = Text::from_lines(&units.split(|&unit| unit == 10).collect::<Vec<_>>()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            Extension::group([language.utf16_extension(), css_completion_support()]),
        )
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(state.text().to_units(), units, "{name}");
        let syntax = css_syntax_utf16(&state).unwrap().unwrap();
        let expected = if row["recovering"].is_null() {
            &row["strict"]
        } else {
            &row["recovering"]
        };
        assert_eq!(&snapshot(syntax.tree()), expected, "{name}");

        let pos = row["pos"].as_u64().unwrap() as usize;
        let sources = completion_sources_at(&state, pos).unwrap();
        let [source] = sources.as_slice() else {
            panic!("{name}: expected one CSS completion source");
        };
        assert!(Arc::ptr_eq(source, css_completion_source()));
        let result = source(&state, pos, false).unwrap().unwrap();
        let options: Vec<_> = result
            .options
            .iter()
            .map(|option| {
                (
                    &option.label,
                    String::from_utf16(option.kind.as_ref().unwrap()).unwrap(),
                )
            })
            .collect();
        assert_eq!(
            json!([result.from, result.to, options]),
            row["completion"],
            "{name}"
        );
    }
}
