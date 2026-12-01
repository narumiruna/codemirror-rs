//! Copy and Move Line in SHA-512-verified commands 6.11.2 and state 6.7.6.
//! Replay: `node crates/parity-tests/tests/fixtures/commands_structured_lines.mjs <archives>`.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditError, EditorSelection, EditorState, Extension, History,
    LINE_SEPARATOR, Text, commands, line_projection::editor_line_extension,
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn read_selection(row: &Value) -> EditorSelection {
    let ranges = row["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let assoc = match r[2].as_i64().unwrap() {
                -1 => Some(Assoc::Before),
                0 => None,
                1 => Some(Assoc::After),
                _ => panic!("invalid association: {r}"),
            };
            EditorSelection::range(
                byte(&r[0]),
                byte(&r[1]),
                r[3].as_f64(),
                r[4].as_u64().map(|n| n.try_into().unwrap()),
                assoc,
            )
        })
        .collect();
    EditorSelection::new(ranges, byte(&row["main"])).unwrap()
}

fn check_snapshot(state: &EditorState, snapshot: &Value, name: &str) {
    assert_eq!(
        json!(state.text().as_str()),
        snapshot["source"],
        "{name}: bytes"
    );
    assert_eq!(
        json!(state.text().to_lines()),
        snapshot["lines"],
        "{name}: logical lines"
    );
    assert_eq!(
        json!(state.slice_doc(0..state.text().len())),
        snapshot["output"],
        "{name}: output separator"
    );
    let selection = state.selection();
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|r| {
            let assoc = match r.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            json!([
                r.anchor(),
                r.head(),
                assoc,
                r.goal_column(),
                r.bidi_level(),
                r.undirectional()
            ])
        })
        .collect();
    assert_eq!(
        json!(selection.main_index()),
        snapshot["main"],
        "{name}: main range"
    );
    assert_eq!(json!(ranges), snapshot["ranges"], "{name}: selection");
}

#[test]
fn structured_line_commands_match_pinned_edits_selection_and_undo() {
    for row in include_str!("fixtures/commands_structured_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let command = row["command"].as_str().unwrap();
        let name = format!("{} ({command})", row["name"].as_str().unwrap());
        let before = &row["before"];
        let lines: Vec<_> = before["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let state = EditorState::create_from_text(
            Text::from_lines(&lines),
            Some(read_selection(before)),
            Extension::group([
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                editor_line_extension(),
                row["separator"]
                    .as_str()
                    .map_or_else(Extension::default, |separator| {
                        LINE_SEPARATOR.of(separator.to_owned())
                    }),
            ]),
        )
        .unwrap();
        let mut history = History::new(state);
        check_snapshot(history.state(), before, &name);
        let run = match command {
            "copyLineUp" => commands::copy_line_up,
            "copyLineDown" => commands::copy_line_down,
            "moveLineUp" => commands::move_line_up,
            "moveLineDown" => commands::move_line_down,
            _ => panic!("invalid command: {command}"),
        };
        let edit = run(history.state()).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(json!(edit.is_some()), row["handled"], "{name}");
        if let Some(edit) = edit {
            let edits: Vec<_> = edit
                .changes()
                .text_changes()
                .map(|(range, insert)| json!([range.start, range.end, insert.to_lines()]))
                .collect();
            assert_eq!(json!(edits), row["edits"], "{name}: edits");
            assert_eq!(edit.user_event(), row["event"].as_str(), "{name}");
            assert_eq!(json!(edit.scroll_into_view()), row["scroll"], "{name}");
            history.update(edit, (), |_| (None, ())).unwrap();
            check_snapshot(history.state(), &row["after"], &name);
            assert!(history.undo().is_some(), "{name}: undo");
            check_snapshot(history.state(), &row["undo"], &format!("{name}: undo"));
        }
    }
}

#[test]
fn copy_with_explicit_ending_keeps_raw_replacement_semantics() {
    let state = EditorState::create_from_text(
        Text::from_lines(&["a\nb", "tail"]),
        None,
        LINE_SEPARATOR.of("||".to_owned()),
    )
    .unwrap();
    let edit = commands::copy_line_with_ending(&state, true, "\r\n")
        .unwrap()
        .unwrap();
    let (range, insert) = edit.changes().text_changes().next().unwrap();
    assert_eq!(*range, 0..0);
    assert_eq!(insert.as_str(), "a\nb\r\n");
    assert_eq!(insert.to_lines(), ["a", "b", ""]);
}

#[test]
fn move_rejects_a_pinned_offset_inside_a_unicode_scalar() {
    let state = EditorState::from_text(Text::from_lines(&["😀x", "q\r\nr", "tail"]));
    // The move shifts by five UTF-16 units, but the parsed insert is four
    // units. The pinned caret lands between the emoji's two UTF-16 units.
    assert_eq!(
        commands::move_line_down(&state).unwrap_err(),
        EditError::InvalidSelection
    );
}
