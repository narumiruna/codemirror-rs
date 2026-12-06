//! Replay edits against the offline pinned Python syntax and local sources.

use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::completion_sources_at;
use codemirror_languages::language::{
    lezer::{ParseError, SyntaxTree},
    python::{
        parse_raw_utf16, python_language, python_syntax_utf16,
        utf16::{local_completion_source, python_extension},
    },
};
use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{ChangeSpec, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn make_state(text: &Text, separator: &[u16], python: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default().with_line_separator(separator).into(),
            python,
        ]),
    )
    .unwrap()
}

fn stored_text(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn edit(state: &EditorState, change: &Value) -> Result<EditorState, EditError> {
    let (start, end, insert): (usize, usize, Vec<u16>) =
        serde_json::from_value(change.clone()).unwrap();
    let insert = Text::from_lines(&[&insert]).unwrap();
    state
        .update_specs(
            &[ChangeSpec {
                range: start..end,
                insert: TextInput::Text(&insert),
            }],
            None,
        )
        .map(|update| update.state)
}

fn nodes(tree: &SyntaxTree) -> Value {
    let mut nodes = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        nodes.push((depth, node.name(), range.start, range.end, node.is_error()));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(nodes)
}

fn check(state: &EditorState, expected: &Value, name: &str) {
    let text = stored_text(expected);
    let syntax = python_syntax_utf16(state).unwrap().unwrap();
    assert_eq!(state.text(), &text, "{name}: stored lines");
    assert_eq!(syntax.text(), &text, "{name}: syntax snapshot text");
    assert_eq!(
        nodes(syntax.tree()),
        expected["nodes"],
        "{name}: attached tree"
    );
    let units = text.to_units();
    let raw = parse_raw_utf16(&units, false).unwrap();
    assert_eq!(nodes(&raw), expected["nodes"], "{name}: raw tree");
    match parse_raw_utf16(&units, true) {
        Ok(strict) => {
            assert!(expected["strictOffset"].is_null(), "{name}");
            assert_eq!(nodes(&strict), expected["nodes"], "{name}: strict tree");
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => {
            assert_eq!(
                json!(offset),
                expected["strictOffset"],
                "{name}: strict offset"
            );
        }
        Err(error) => panic!("{name}: {error}"),
    }
    for query in expected["queries"].as_array().unwrap() {
        let at: usize = serde_json::from_value(query[0].clone()).unwrap();
        let sources = completion_sources_at(state, at).unwrap();
        let [local, _global] = sources.as_slice() else {
            panic!("{name}: expected two Python sources at {at}");
        };
        assert!(Arc::ptr_eq(local, local_completion_source()));
        let results = [false, true].map(|explicit| {
            local(state, at, explicit).unwrap().map(|result| {
                let options: Vec<_> = result
                    .options
                    .iter()
                    .map(|item| {
                        (
                            &item.label,
                            String::from_utf16(item.kind.as_ref().unwrap()).unwrap(),
                        )
                    })
                    .collect();
                json!([result.from, result.to, result.filter, options])
            })
        });
        assert_eq!(json!(results), query[1], "{name}: local completion at {at}");
    }
}

#[test]
fn incomplete_python_recovers_exact_trees_and_local_completions() {
    for line in include_str!("fixtures/python_completion_recovery.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let original = stored_text(&row["start"]);
        let before = make_state(&original, &separator, python_extension());
        check(&before, &row["start"], name);

        let strict = make_state(
            &original,
            &separator,
            python_language()
                .configure(Some(true), None)
                .utf16_extension(),
        );
        let rejection = edit(&strict, &row["edit"]).err();
        let Some(EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. },
        ))) = rejection
        else {
            panic!("{name}: expected a strict syntax rejection, got {rejection:?}");
        };
        assert_eq!(json!(offset), row["damaged"]["strictOffset"], "{name}");
        assert_eq!(strict.text(), &original);

        let damaged =
            edit(&before, &row["edit"]).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        check(&damaged, &row["damaged"], name);
        let fresh = make_state(
            &stored_text(&row["damaged"]),
            &separator,
            python_extension(),
        );
        check(&fresh, &row["damaged"], name);
        let restored = edit(&damaged, &row["restore"]).unwrap();
        check(&restored, &row["start"], name);
        check(&before, &row["start"], name);
    }
}
