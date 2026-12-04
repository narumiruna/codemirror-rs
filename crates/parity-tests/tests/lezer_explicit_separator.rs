use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    Transaction,
    commands::Indentation,
    language::{IndentOptions, fold::foldable_in_state, get_indentation},
    language_data::{NativeLanguage, NativeSyntax, attached_language_snapshot, lezer_language},
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_explicit_separator.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn verify(state: &EditorState, source: &str, expected: &Value, label: &str) {
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::LezerGrammar(doc) = snapshot.syntax() else {
        panic!("expected Lezer grammar syntax")
    };
    assert_eq!(state.text().as_str(), source, "{label}");
    assert_eq!(doc.text().as_str(), source, "{label}");
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let depth = std::iter::successors(node.parent(), |parent| parent.parent()).count();
            let range = node.range();
            json!([depth, node.kind().name(), range.start, range.end])
        })
        .collect();
    assert_eq!(json!(nodes), expected["nodes"], "{label}, syntax tree");
    let lines: Vec<_> = (1..=doc.syntax_lines().line_count())
        .map(|number| {
            let line = doc.syntax_lines().line(number).unwrap().range;
            let indent =
                get_indentation(state, line.start, IndentOptions::default(), None).unwrap();
            let fold = foldable_in_state(state, line.start, line.end);
            json!([
                line.start,
                line.end,
                indent,
                fold.map(|range| [range.start, range.end])
            ])
        })
        .collect();
    assert_eq!(json!(lines), expected["lines"], "{label}, line services");
}

#[test]
fn synchronous_lezer_preserves_lone_cr_in_explicit_lines() {
    for case in cases().filter(|case| case["input"].is_null()) {
        let separator = case["separator"].as_str();
        let policy =
            separator.map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
        let source = case["source"].as_str().unwrap();
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(case["byteEdit"].clone()).unwrap();
        for strict in [false, true] {
            let label = format!("{}, {separator:?}, strict={strict}", case["name"]);
            let mut state = EditorState::with_extensions(
                source,
                Extension::group([
                    policy.clone(),
                    lezer_language().configure(Some(strict), None).extension(),
                ]),
            )
            .unwrap();
            verify(&state, source, &case["before"], &label);
            let changes = ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            verify(
                &state,
                case["editedSource"].as_str().unwrap(),
                &case["after"],
                &label,
            );
        }
    }
}

#[test]
fn lezer_typed_closer_uses_the_same_line_policy_as_syntax() {
    for case in cases().filter(|case| case["input"] == true) {
        let separator = case["separator"].as_str();
        let policy =
            separator.map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
        let source = case["source"].as_str().unwrap();
        let mode = NativeLanguage::LezerGrammar.support();
        for attached in [false, true] {
            let label = format!("{}, {separator:?}, attached={attached}", case["name"]);
            let indent = Indentation::default();
            let support = if attached {
                lezer_language().extension()
            } else {
                mode.indent_on_input(indent)
            };
            let mut state =
                EditorState::with_extensions(source, Extension::group([policy.clone(), support]))
                    .unwrap();
            state
                .update(
                    Transaction::default()
                        .with_selection(EditorSelection::single(source.len(), source.len())),
                )
                .unwrap();
            let input = state
                .replace_selection("}")
                .unwrap()
                .with_user_event("input.type");
            let tx = if attached {
                attached_language_snapshot(&state)
                    .unwrap()
                    .reindent_input(&state, input, indent)
                    .unwrap()
            } else {
                input
            };
            state.update(tx).unwrap();
            assert_eq!(json!(state.text().as_str()), case["result"], "{label}");
            assert_eq!(
                json!(state.selection().main().head()),
                case["caret"],
                "{label}"
            );
        }
    }
}

#[test]
fn synchronous_lezer_rebuilds_only_on_a_line_policy_change() {
    let default = cases()
        .find(|case| case["name"] == "line comment" && case["separator"].is_null())
        .unwrap();
    let explicit = cases()
        .find(|case| case["name"] == "line comment" && case["separator"] == "||")
        .unwrap();
    let explicit_lf = cases()
        .find(|case| case["name"] == "line comment" && case["separator"] == "\n")
        .unwrap();
    let source = default["source"].as_str().unwrap();
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        source,
        Extension::group([slot.of(Extension::default()), lezer_language().extension()]),
    )
    .unwrap();
    let old_state = state.clone();
    let before = attached_language_snapshot(&state).unwrap();
    let change_separator = |value: &str| {
        Transaction::default().with_effects([slot.reconfigure(LINE_SEPARATOR.of(value.into()))])
    };
    state.update(change_separator("||")).unwrap();
    let after = attached_language_snapshot(&state).unwrap();
    assert!(!Arc::ptr_eq(&before, &after));
    verify(
        &old_state,
        source,
        &default["before"],
        "old default snapshot",
    );
    verify(&state, source, &explicit["before"], "explicit snapshot");
    state.update(change_separator("\r\n")).unwrap();
    assert!(Arc::ptr_eq(
        &after,
        &attached_language_snapshot(&state).unwrap()
    ));
    state.update(change_separator("\n")).unwrap();
    assert!(!Arc::ptr_eq(
        &after,
        &attached_language_snapshot(&state).unwrap()
    ));
    verify(
        &state,
        source,
        &explicit_lf["before"],
        "explicit LF snapshot",
    );
    state.update(change_separator("")).unwrap();
    verify(
        &state,
        source,
        &default["before"],
        "restored default snapshot",
    );
}
