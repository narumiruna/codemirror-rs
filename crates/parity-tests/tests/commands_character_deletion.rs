//! Stock character deletion captured by `fixtures/commands_character_deletion.mjs`.

use std::num::NonZeroUsize;

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditorSelection, EditorState, Extension, READ_ONLY, TAB_SIZE,
    Text,
    commands::{
        CommandResult, delete_char_backward, delete_char_backward_strict, delete_char_forward,
    },
    language::{INDENT_UNIT, IndentStyle},
    line_projection::{editor_line_extension, splits_crlf},
    view::ANNOUNCE,
};
use serde_json::Value;

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn selection(ranges: &Value, assoc: &Value, main: &Value) -> EditorSelection {
    let ranges = ranges.as_array().unwrap();
    let assoc = assoc.as_array().unwrap();
    assert_eq!(ranges.len(), assoc.len());
    EditorSelection::new(
        ranges
            .iter()
            .zip(assoc)
            .map(|(pair, side)| {
                let side = match side.as_i64().unwrap() {
                    -1 => Some(Assoc::Before),
                    0 => None,
                    1 => Some(Assoc::After),
                    _ => panic!("invalid association"),
                };
                EditorSelection::range(byte(&pair[0]), byte(&pair[1]), None, None, side)
            })
            .collect(),
        byte(main),
    )
    .unwrap()
}

fn check_deletion(command: &str) {
    let run = match command {
        "forward" => delete_char_forward,
        "strict" => delete_char_backward_strict,
        "indent" => delete_char_backward,
        _ => panic!("unknown command"),
    };
    for line in include_str!("fixtures/commands_character_deletion.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["command"] != command {
            continue;
        }
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(selection(&row["before"], &row["beforeAssoc"], &row["main"])),
            Extension::group([
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                READ_ONLY.of(row["readOnly"].as_bool().unwrap()),
                INDENT_UNIT.of(IndentStyle::parse(row["unit"].as_str().unwrap()).unwrap()),
                TAB_SIZE.of(NonZeroUsize::new(byte(&row["tabSize"])).unwrap()),
                editor_line_extension(),
            ]),
        )
        .unwrap();
        let edit = run(&state).unwrap();
        assert_eq!(edit.is_some(), row["handled"].as_bool().unwrap(), "{name}");
        let Some(edit) = edit else { continue };
        assert_eq!(edit.user_event(), row["event"].as_str(), "{name}: event");
        assert_eq!(
            edit.scroll_into_view(),
            row["scroll"].as_bool().unwrap(),
            "{name}: scroll"
        );
        let announcement = edit
            .effects()
            .iter()
            .find_map(|effect| effect.get(&ANNOUNCE));
        assert_eq!(
            announcement.map(String::as_str),
            row["announcement"].as_str(),
            "{name}: announcement"
        );
        let changes: Vec<_> = edit
            .changes()
            .changes()
            .map(|(range, insert)| {
                assert!(
                    insert.is_empty(),
                    "{name}: character deletion only removes text"
                );
                [range.start, range.end]
            })
            .collect();
        assert_eq!(
            changes,
            serde_json::from_value::<Vec<[usize; 2]>>(row["changes"].clone()).unwrap(),
            "{name}: edits"
        );
        state.apply(edit).unwrap().unwrap();
        assert_eq!(
            state.text().as_str(),
            row["output"].as_str().unwrap(),
            "{name}: text"
        );
        let expected = selection(&row["after"], &row["afterAssoc"], &row["afterMain"]);
        assert!(
            state.selection().eq_with_assoc(&expected),
            "{name}: expected {expected:?}, got {:?}",
            state.selection()
        );
    }
}

#[test]
fn forward_character_deletion_matches_pinned_clusters() {
    check_deletion("forward");
}

#[test]
fn strict_backspace_matches_pinned_clusters() {
    check_deletion("strict");
}

#[test]
fn indent_backspace_matches_pinned_stops_and_clusters() {
    check_deletion("indent");
}

#[test]
fn character_deletion_respects_native_line_break_safety() {
    for (run, at) in [
        (delete_char_forward as fn(&EditorState) -> CommandResult, 2),
        (delete_char_backward_strict, 3),
        (delete_char_backward, 3),
    ] {
        // Byte 4 has no CodeMirror position because it splits CRLF.
        let mut state = EditorState::create_from_text(
            Text::new("猫\r\n😀"),
            Some(EditorSelection::single(4, 4)),
            editor_line_extension(),
        )
        .unwrap();
        let edit = run(&state).unwrap().unwrap();
        for (range, _) in edit.changes().changes() {
            assert!(!splits_crlf(state.text().as_str(), range.start));
            assert!(!splits_crlf(state.text().as_str(), range.end));
        }
        state.apply(edit).unwrap().unwrap();
        assert_eq!(state.text().as_str(), "猫😀");
        assert_eq!(state.selection().main().head(), 3);

        // Removing X would combine two distinct logical breaks into one CRLF.
        let state = EditorState::create_from_text(
            Text::new("a\rX\nb"),
            Some(EditorSelection::single(at, at)),
            editor_line_extension(),
        )
        .unwrap();
        assert!(run(&state).unwrap().is_none());
    }
}
