//! Replay word bounds in the installed logical-line view against state 6.7.6.

use std::{ops::Range, sync::Arc};

use codemirror_state::{
    Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    line_projection::editor_line_extension, word_characters,
};
use serde_json::Value;

fn check_words(state: &EditorState, row: &Value) {
    let byte = |number: &Value| usize::try_from(number.as_u64().unwrap()).unwrap();
    assert_eq!(state.text().as_str(), row["source"].as_str().unwrap());
    for probe in row["words"].as_array().unwrap() {
        let position = byte(&probe[0]);
        let expected: Option<Range<usize>> =
            (!probe[1].is_null()).then(|| byte(&probe[1][0])..byte(&probe[1][1]));
        assert_eq!(
            state.word_range_at(position),
            expected,
            "{} at byte {position}",
            row["id"]
        );
    }
}

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/state_word_projected_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn words_do_not_cross_projected_line_breaks() {
    for row in cases() {
        let source = row["source"].as_str().unwrap();
        let separator = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |separator| {
                LINE_SEPARATOR.of(separator.to_owned())
            });
        let provider = word_characters(move |state, at| {
            assert!(state.text().as_str().contains('\r'));
            assert!(state.text().is_char_boundary(at));
            Some(Arc::from("#"))
        });
        let state = EditorState::with_extensions(
            source,
            Extension::group([editor_line_extension(), separator, provider]),
        )
        .unwrap();
        check_words(&state, &row);
        if let Some(crlf) = source.find("\r\n") {
            assert_eq!(state.word_range_at(crlf + 1), None);
        }
    }
}

#[test]
fn changing_the_line_policy_changes_word_boundaries_without_changing_bytes() {
    let row = cases().find(|row| row["id"] == "joiner-before-cr").unwrap();
    let source = row["source"].as_str().unwrap();
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        source,
        Extension::group([
            editor_line_extension(),
            slot.of(LINE_SEPARATOR.of("\n".into())),
        ]),
    )
    .unwrap();
    let before = 0..source.len();
    assert_eq!(state.word_range_at(0), Some(before.clone()));
    assert_eq!(EditorState::new(source).word_range_at(0), Some(before));

    state
        .update(Transaction::default().with_effects([slot.reconfigure(Extension::default())]))
        .unwrap();
    check_words(&state, &row);
}
