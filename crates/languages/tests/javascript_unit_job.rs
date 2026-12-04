//! Offline replay of pinned CodeMirror handles and the Lezer JavaScript parser.

use codemirror_languages::language::{
    javascript::{
        JavascriptOptions, JavascriptUnitParseJob, javascript_language, javascript_syntax_utf16,
    },
    lezer::{ParseError, SyntaxTree},
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
    TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};

fn rows(tree: &SyntaxTree) -> Value {
    let mut rows = Vec::new();
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn advance(
    job: &mut JavascriptUnitParseJob,
    cutoff: usize,
    len: usize,
) -> Result<(Value, bool, usize), ParseError> {
    for _ in 0..=len {
        let step = job.advance(cutoff, 1)?;
        assert!(step.rounds <= 1);
        if let Some(out) = step.output {
            return Ok((rows(&out.tree), out.complete, out.parsed_to));
        }
        assert_eq!(step.rounds, 1);
    }
    panic!("position rounds did not finish");
}

#[test]
fn jobs_keep_the_direct_input_cap() {
    for strict in [false, true] {
        let language =
            javascript_language(JavascriptOptions::default()).configure(Some(strict), None);
        assert!(matches!(
            language.parse_job_utf16(vec![0xd800; (1 << 20) + 1]),
            Err(ParseError::LimitExceeded { offset: 0 })
        ));
    }
}

fn check_complete(
    got: Result<(Value, bool, usize), ParseError>,
    expected: &Value,
    len: usize,
    label: &str,
) {
    if let Some(offset) = expected["offset"].as_u64() {
        assert!(
            matches!(got, Err(ParseError::UnexpectedToken { offset: at, .. }) if at as u64 == offset),
            "{label}: {got:?}"
        );
    } else {
        assert_eq!(got.unwrap(), (expected.clone(), true, len), "{label}");
    }
}

#[test]
fn contextual_tokens_in_fresh_accepted_and_strict_views() {
    let mut fixture = include_str!("fixtures/javascript_unit_job.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let pins = fixture.next().unwrap();
    assert_eq!(pins["archives"][0][0], "@codemirror/lang-javascript");
    assert_eq!(pins["archives"][0][1], "6.2.5");
    assert_eq!(pins["archives"][1][0], "@lezer/javascript");
    assert_eq!(pins["archives"][1][1], "1.5.7");
    for case in fixture {
        let dialect = case["dialect"].as_u64().unwrap();
        let options = JavascriptOptions {
            typescript: dialect & 1 != 0,
            jsx: dialect & 2 != 0,
        };
        let language = javascript_language(options);
        let lines: Vec<Vec<u16>> = serde_json::from_value(case["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let original = text.to_units();
        for view in case["views"].as_array().unwrap() {
            let strict = view["strict"].as_bool().unwrap();
            let language = if strict {
                language.configure(Some(true), None)
            } else {
                language.clone()
            };
            let label = format!("{} (strict={strict})", case["name"]);
            let expected = &view["full"];
            let source = if case["edit"].is_null() {
                original.clone()
            } else {
                let (from, to, insert): (usize, usize, Vec<u16>) =
                    serde_json::from_value(case["edit"].clone()).unwrap();
                let state = EditorState::new_with_extensions(
                    TextInput::Text(&text),
                    EditorSelection::single(0, 0),
                    Extension::group([
                        StateConfig::default().with_line_separator(&[10]).into(),
                        language.utf16_extension(),
                    ]),
                )
                .unwrap();
                let mut editor = EditorView::new(state);
                let old = javascript_syntax_utf16(editor.state()).unwrap().unwrap();
                let mut old_job = language.parse_job_utf16(original.clone()).unwrap();
                let (_, complete, covered) =
                    advance(&mut old_job, from - 1, original.len()).unwrap();
                assert!(!complete);
                assert_eq!(covered, from - 1);
                let accepted = editor
                    .dispatch(&[TransactionSpec {
                        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                            range: from..to,
                            insert: TextInput::Units(&insert),
                        }])),
                        ..Default::default()
                    }])
                    .unwrap();
                assert!(accepted.doc_changed());
                let current = javascript_syntax_utf16(editor.state()).unwrap().unwrap();
                assert_eq!(rows(old.tree()), view["before"], "{label}: initial view");
                assert_eq!(rows(current.tree()), *expected, "{label}: accepted view");
                check_complete(
                    advance(&mut old_job, original.len(), original.len()),
                    &view["before"],
                    original.len(),
                    &label,
                );
                editor.state().text().to_units()
            };
            let len = source.len();
            let cutoff = serde_json::from_value(view["cutoff"].clone()).unwrap();
            check_complete(
                language
                    .parse_utf16(&source)
                    .map(|tree| (rows(&tree), true, len)),
                expected,
                len,
                &label,
            );
            let mut fresh = language.parse_job_utf16(source.clone()).unwrap();
            check_complete(advance(&mut fresh, len, len), expected, len, &label);
            let mut resumed = language.parse_job_utf16(source.clone()).unwrap();
            assert!(resumed.advance(cutoff, 0).unwrap().output.is_none());
            let stage = advance(&mut resumed, cutoff, len);
            if view["stage"].is_null() {
                assert!(
                    matches!(stage, Err(ParseError::UnexpectedToken { .. })),
                    "{label}: expected a strict cutoff error: {stage:?}"
                );
            } else if case["witness"] == true && !strict {
                // Both branches scanned through the cutoff. The recovery
                // stage does not select the same branch as pinned stopAt.
                let (native, complete, parsed_to) = stage.unwrap();
                assert_eq!((complete, parsed_to), (false, 15));
                assert_eq!(native[0][4], 16);
                assert_eq!(view["stage"][0][4], 17);
                for (rows, node) in [
                    (&native, "InstantiationExpression"),
                    (&view["stage"], "BitOp"),
                ] {
                    assert!(rows.as_array().unwrap().iter().any(|row| row[2] == node));
                }
            } else {
                assert_eq!(
                    stage.unwrap(),
                    (view["stage"].clone(), false, cutoff),
                    "{label}: stage"
                );
                assert_eq!(
                    resumed
                        .advance(cutoff, 0)
                        .unwrap()
                        .output
                        .unwrap()
                        .parsed_to,
                    cutoff
                );
            }
            check_complete(advance(&mut resumed, len, len), expected, len, &label);
            assert!(resumed.advance(len, 1).unwrap().output.is_none());
        }
    }
}
