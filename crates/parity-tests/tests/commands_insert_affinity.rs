//! Selection affinity from SHA-512-pinned commands 6.11.2 and state 6.7.6.
//! Regenerate: `node crates/parity-tests/tests/fixtures/commands_insert_affinity.mjs <archives>`.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditorSelection, EditorState, Extension, READ_ONLY, Text,
    commands, line_projection::editor_line_extension,
};
use serde_json::{Value, json};

type RangeFields = (usize, usize, i8, Option<f64>, Option<u8>);

fn selection(value: &Value) -> EditorSelection {
    let ranges: Vec<RangeFields> = serde_json::from_value(value["ranges"].clone()).unwrap();
    EditorSelection::new(
        ranges
            .into_iter()
            .map(|(anchor, head, assoc, goal, bidi)| {
                let assoc = match assoc {
                    -1 => Some(Assoc::Before),
                    0 => None,
                    1 => Some(Assoc::After),
                    _ => panic!("invalid association: {assoc}"),
                };
                EditorSelection::range(anchor, head, goal, bidi, assoc)
            })
            .collect(),
        serde_json::from_value(value["main"].clone()).unwrap(),
    )
    .unwrap()
}

fn snapshot(selection: &EditorSelection) -> Value {
    let ranges: Vec<RangeFields> = selection
        .ranges()
        .iter()
        .map(|range| {
            let assoc = match range.assoc() {
                Some(Assoc::Before) => -1,
                None => 0,
                Some(Assoc::After) => 1,
            };
            (
                range.anchor(),
                range.head(),
                assoc,
                range.goal_column(),
                range.bidi_level(),
            )
        })
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

fn check_command(command: &str, run: fn(&EditorState) -> commands::CommandResult) {
    let rows: Vec<Value> = include_str!("fixtures/commands_insert_affinity.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|row: &Value| row["command"] == command)
        .collect();
    assert!(!rows.is_empty(), "{command}: missing replay cases");
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(selection(&row["before"])),
            Extension::group([
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                READ_ONLY.of(row["readOnly"] == true),
                editor_line_extension(),
            ]),
        )
        .unwrap();
        let proposal = run(&state).unwrap();
        assert_eq!(proposal.is_some(), row["handled"] == true, "{name}");
        assert_eq!(state.text().as_str(), source, "{name}: before acceptance");
        assert_eq!(snapshot(state.selection()), row["before"], "{name}: input");
        if let Some(edit) = proposal {
            let changes: Vec<_> = edit
                .changes()
                .changes()
                .map(|(range, insert)| json!([range.start, range.end, insert]))
                .collect();
            assert_eq!(json!(changes), row["edits"], "{name}: edits");
            assert_eq!(edit.user_event(), row["event"].as_str(), "{name}");
            assert_eq!(edit.scroll_into_view(), row["scroll"] == true, "{name}");
            assert_eq!(
                snapshot(edit.selection().unwrap()),
                row["after"],
                "{name}: proposed cursor association"
            );
            state.update(edit).unwrap();
            assert_eq!(
                state.text().as_str(),
                row["text"].as_str().unwrap(),
                "{name}"
            );
            assert_eq!(
                snapshot(state.selection()),
                row["after"],
                "{name}: accepted"
            );
        }
    }
}

#[test]
fn inserted_newlines_leave_carets_associated_with_the_break() {
    check_command("insertNewline", commands::insert_newline);
}

#[test]
fn inserted_tabs_leave_carets_associated_with_the_tab() {
    check_command("insertTab", commands::insert_tab);
}

#[test]
fn other_newline_commands_do_not_set_caret_association() {
    check_command(
        "insertNewlineKeepIndent",
        commands::insert_newline_keep_indent,
    );
    check_command("splitLine", commands::split_line);
}
