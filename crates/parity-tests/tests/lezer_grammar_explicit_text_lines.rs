use codemirror_rs::{
    Change, ChangeSet, EditorState, Text, Transaction,
    language::{IndentOptions, fold::foldable_in_state, get_indentation},
    language_data::{NativeSyntax, attached_language_snapshot, lezer_language},
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_grammar_explicit_text_lines.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

fn verify(state: &EditorState, source: &str, expected: &Value, label: &str) {
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::LezerGrammar(doc) = snapshot.syntax() else {
        panic!("expected Lezer grammar syntax");
    };
    assert_eq!(state.text().as_str(), source, "{label}");
    assert_eq!(doc.text(), state.text(), "{label}");
    let lines = doc.syntax_lines();
    let services: Vec<_> = (1..=lines.line_count())
        .map(|number| {
            let range = lines.line(number).unwrap().range;
            let indent =
                get_indentation(state, range.start, IndentOptions::default(), None).unwrap();
            let fold = foldable_in_state(state, range.start, range.end);
            json!([
                range.start,
                range.end,
                indent,
                fold.map(|range| [range.start, range.end])
            ])
        })
        .collect();
    assert_eq!(
        json!(services),
        expected["lines"],
        "{label}, syntax lines and services"
    );
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let depth = std::iter::successors(node.parent(), |parent| parent.parent()).count();
            let range = node.range();
            json!([depth, node.kind().name(), range.start, range.end])
        })
        .collect();
    assert_eq!(json!(nodes), expected["nodes"], "{label}, syntax tree");
}

fn verify_update(mut state: EditorState, case: &Value, label: &str) {
    verify(
        &state,
        case["source"].as_str().unwrap(),
        &case["before"],
        label,
    );
    let (from, to, insert): (usize, usize, String) =
        serde_json::from_value(case["edit"].clone()).unwrap();
    let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
    state.update(Transaction::new(changes)).unwrap();
    verify(
        &state,
        case["editedSource"].as_str().unwrap(),
        &case["after"],
        label,
    );
}

#[test]
fn synchronous_attachments_keep_configured_text_lines() {
    for case in cases().filter(|case| case["separator"].is_string()) {
        for strict in [false, true] {
            let state = EditorState::with_line_separator(
                case["input"].as_str().unwrap(),
                case["separator"].as_str().unwrap(),
                lezer_language().configure(Some(strict), None).extension(),
            )
            .unwrap();
            verify_update(state, &case, &format!("{}, strict={strict}", case["name"]));
        }
    }
}

#[test]
fn synchronous_attachments_keep_stored_line_bounds_without_a_separator_facet() {
    let case = cases()
        .find(|case| case["name"] == "CRLF, LF, and lone CR inside a line")
        .unwrap();
    let lines: Vec<_> = case["input"]
        .as_str()
        .unwrap()
        .split(case["separator"].as_str().unwrap())
        .collect();
    for strict in [false, true] {
        let state = EditorState::create_from_text(
            Text::from_lines(&lines),
            None,
            lezer_language().configure(Some(strict), None).extension(),
        )
        .unwrap();
        verify_update(state, &case, &format!("stored text, strict={strict}"));
    }
}

#[test]
fn synchronous_attachments_still_project_raw_editor_lines() {
    let case = cases().find(|case| case["separator"].is_null()).unwrap();
    for strict in [false, true] {
        let state = EditorState::with_extensions(
            case["source"].as_str().unwrap(),
            lezer_language().configure(Some(strict), None).extension(),
        )
        .unwrap();
        verify_update(state, &case, &format!("raw text, strict={strict}"));
    }
}
