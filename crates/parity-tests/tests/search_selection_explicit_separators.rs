//! Selection-based marks and commands from the pinned Search distribution.
//! The fixture records UTF-8 byte ranges in the pinned document's flattened text.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    SelectionRange, Text,
    search::{
        HighlightSelectionOptions, highlight_selection_matches, select_next_occurrence,
        select_selection_matches,
    },
    view::{SCROLL_INTO_VIEW, Viewport},
};
use serde_json::{Value, json};

fn bytes(value: &Value) -> [usize; 2] {
    serde_json::from_value(value.clone()).unwrap()
}

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_selection_explicit_separators.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "selection")
}

fn state(row: &Value) -> EditorState {
    let ranges = row["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|range| {
            let [a, h] = bytes(range);
            SelectionRange::new(a, h)
        })
        .collect();
    let main = serde_json::from_value(row["main"].clone()).unwrap();
    let lines: Vec<_> = row["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    let text = Text::from_lines(&lines);
    assert_eq!(text.as_str(), row["source"]);
    EditorState::create_from_text(
        text,
        Some(EditorSelection::new(ranges, main).unwrap()),
        Extension::group([
            ALLOW_MULTIPLE_SELECTIONS.of(true),
            LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()),
        ]),
    )
    .unwrap()
}

fn check_cases(mut check: impl FnMut(&Value) -> bool) {
    let differences: Vec<_> = cases()
        .filter(|row| !check(row))
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    assert!(differences.is_empty(), "mismatches: {differences:?}");
}

#[test]
fn selection_marks_match_pinned_separator_handling() {
    check_cases(|row| {
        let state = state(row);
        let viewport = Viewport::around(
            state.text(),
            row["visible"].as_array().unwrap().iter().map(|range| {
                let [from, to] = bytes(range);
                from..to
            }),
        )
        .unwrap();
        let options = HighlightSelectionOptions {
            whole_words: row["wholeWords"] == true,
            ..HighlightSelectionOptions::default()
        };
        let options = HighlightSelectionOptions {
            min_selection_length: serde_json::from_value(row["min"].clone())
                .unwrap_or(options.min_selection_length),
            max_matches: serde_json::from_value(row["max"].clone()).unwrap_or(options.max_matches),
            ..options
        };
        let marks = highlight_selection_matches(&state, &viewport, options).unwrap();
        let marks: Vec<_> = marks
            .iter(0)
            .map(|mark| json!([mark.from, mark.to, mark.value.class()]))
            .collect();
        matches_reference(row, "marks", json!(marks))
    });
}

#[test]
fn selection_commands_match_pinned_separator_handling() {
    check_cases(|row| {
        let mut equal = true;
        for (key, command) in [
            ("all", select_selection_matches as fn(&EditorState) -> _),
            ("next", select_next_occurrence),
        ] {
            let mut state = state(row);
            let tx = command(&state);
            let handled = tx.is_some();
            let scroll = tx.as_ref().and_then(|tx| {
                tx.effects()
                    .iter()
                    .find_map(|effect| effect.get(&SCROLL_INTO_VIEW).map(|s| s.range.head()))
            });
            if let Some(tx) = tx {
                assert!(tx.changes().is_empty());
                state.update(tx).unwrap();
            }
            let selection = state.selection();
            let ranges: Vec<_> = selection
                .ranges()
                .iter()
                .map(|range| [range.anchor(), range.head()])
                .collect();
            equal &= matches_reference(
                row,
                key,
                json!({"handled": handled, "ranges": ranges, "main": selection.main_index(), "scroll": scroll}),
            );
        }
        equal
    });
}

#[test]
fn a_selection_that_splits_crlf_keeps_native_matching() {
    let state = EditorState::create_from_text(
        Text::new("a\r\nb | a\r\nb"),
        Some(EditorSelection::single(0, 2)),
        LINE_SEPARATOR.of("::".to_owned()),
    )
    .unwrap();
    let expected = [SelectionRange::new(0, 2), SelectionRange::new(7, 9)];
    for command in [
        select_selection_matches as fn(&EditorState) -> _,
        select_next_occurrence,
    ] {
        let tx = command(&state).unwrap();
        assert_eq!(tx.selection().unwrap().ranges(), expected);
    }
    let marks = highlight_selection_matches(
        &state,
        &Viewport::complete(state.text()),
        HighlightSelectionOptions::default(),
    )
    .unwrap();
    let ranges: Vec<_> = marks.iter(0).map(|mark| mark.from..mark.to).collect();
    assert_eq!(ranges, vec![7..9]);
}

#[test]
fn raw_text_configured_with_lf_keeps_legacy_crlf_matching() {
    let state = EditorState::create_from_text(
        Text::new("a\r\r\nb | a\r\r\nb"),
        Some(EditorSelection::single(0, 5)),
        LINE_SEPARATOR.of("\n".to_owned()),
    )
    .unwrap();
    let marks = highlight_selection_matches(
        &state,
        &Viewport::complete(state.text()),
        HighlightSelectionOptions {
            min_selection_length: 4,
            ..HighlightSelectionOptions::default()
        },
    )
    .unwrap();
    let ranges: Vec<_> = marks.iter(0).map(|mark| mark.from..mark.to).collect();
    assert_eq!(ranges, vec![8..13]);
}

fn matches_reference(row: &Value, key: &str, actual: Value) -> bool {
    let mut expected = row[key].clone();
    if let Some(fields) = expected.as_object_mut() {
        // The reference throws on zero results for Select All. Native Search
        // leaves the selection unchanged and reports the command as unhandled.
        fields.remove("referenceError");
    }
    if actual == expected {
        true
    } else {
        eprintln!("{} {key}: expected {expected}, got {actual}", row["id"]);
        false
    }
}
