use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use codemirror_rs::{
    language::{
        go::{GoUnitViewport, go_syntax_utf16, utf16::go_extension},
        lezer::{ParseError, SyntaxTree},
    },
    language_data::go_language,
    utf16::{EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = (Value, Vec<u16>)> {
    include_str!("fixtures/go_import_recovery.jsonl")
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            let units = serde_json::from_value(row["units"].clone()).unwrap();
            (row, units)
        })
}

fn rows(tree: &SyntaxTree, offset: impl Fn(usize) -> usize) -> Value {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let span = node.range();
        rows.push(json!([
            depth,
            node.term(),
            offset(span.start),
            offset(span.end)
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

#[test]
fn raw_go_import_recovery_matches_pinned_trees() {
    let stock = go_language();
    let strict = stock.configure(Some(true), None);
    for (case, units) in cases() {
        let name = &case["name"];
        if let Some(expected) = case["offset"].as_u64() {
            let Err(ParseError::UnexpectedToken { offset, .. }) = strict.parse_utf16(&units) else {
                panic!("expected a strict Go parse error: {name}");
            };
            assert_eq!(json!(offset), expected, "strict: {name}");
        } else {
            assert!(strict.parse_utf16(&units).is_ok(), "strict: {name}");
        }
        let tree = stock.parse_utf16(&units).unwrap();
        assert_eq!(rows(&tree, |at| at), case["rows"], "units: {name}");
        if let Ok(source) = String::from_utf16(&units) {
            let tree = stock.parse(&source).unwrap();
            assert_eq!(
                rows(&tree, |at| source[..at].encode_utf16().count()),
                case["rows"],
                "bytes: {name}"
            );
        }
    }
}

fn attach(units: &[u16], language: Extension) -> EditorState {
    let doc = Text::from_lines(&units.split(|&unit| unit == 10).collect::<Vec<_>>()).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([
            language,
            StateConfig::default().with_line_separator(&[58, 58]).into(),
        ]),
    )
    .unwrap()
}

fn check_ensured(state: &EditorState, case: &Value, units: &[u16]) {
    // The fixture compares ensureSyntaxTree at EOF, not the timed initial tree.
    let (_, syntax) = GoUnitViewport::default()
        .ensure(state, units.len(), usize::MAX)
        .unwrap();
    let syntax = syntax.expect("complete Go syntax");
    assert!(syntax.complete());
    assert_eq!(syntax.text().to_units(), units, "{}", case["name"]);
    assert_eq!(
        rows(syntax.tree(), |at| at),
        case["rows"],
        "{}",
        case["name"]
    );
}

#[test]
fn attached_go_import_recovery_matches_pinned_trees() {
    for (case, units) in cases() {
        check_ensured(&attach(&units, go_extension()), &case, &units);
    }
}

#[test]
fn import_recovery_finishes_after_the_initial_slice_expires() {
    let (case, units) = cases()
        .find(|(case, _)| case["name"] == "coverage witness")
        .unwrap();
    let now = AtomicU64::new(0);
    let language =
        go_language().timed_viewport_extension_utf16(move || now.fetch_add(21, Ordering::Relaxed));
    let state = attach(&units, language);
    let initial = go_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(
        (initial.parsed_to(), initial.tree().root().range().end),
        (7, 8)
    );
    check_ensured(&state, &case, &units);
    assert!(Arc::ptr_eq(
        &go_syntax_utf16(&state).unwrap().unwrap(),
        &initial
    ));
}

#[test]
fn stepped_go_import_recovery_matches_pinned_trees() {
    for (case, units) in cases() {
        let len = units.len();
        let mut job = go_language().parse_job_utf16(units);
        let output = (0..=len)
            .find_map(|_| {
                let step = job.advance(len, 1).unwrap();
                assert!(step.rounds <= 1);
                step.output
            })
            .expect("finished within one round per unit plus EOF");
        assert!(output.complete);
        assert_eq!(output.parsed_to, len);
        assert_eq!(
            rows(&output.tree, |at| at),
            case["rows"],
            "{}",
            case["name"]
        );
    }
}
