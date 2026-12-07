//! Blocked line moves in pinned commands 6.11.2 and state 6.7.6.
//! Regenerate: `node crates/parity-tests/tests/fixtures/commands_move_line.mjs <archives>`.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditError, EditorSelection, EditorState, Extension,
    READ_ONLY, Text, commands,
    line_projection::{editor_line_extension, splits_crlf},
};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/commands_move_line.jsonl");

fn index(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn read_assoc(value: &Value) -> Option<Assoc> {
    match value.as_i64().unwrap() {
        -1 => Some(Assoc::Before),
        0 => None,
        1 => Some(Assoc::After),
        _ => panic!("invalid association: {value}"),
    }
}

fn read_selection(value: &Value) -> EditorSelection {
    let ranges = value["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            EditorSelection::range(
                index(&r[0]),
                index(&r[1]),
                r[3].as_f64(),
                r[4].as_u64().map(|level| level.try_into().unwrap()),
                read_assoc(&r[2]),
            )
        })
        .collect();
    EditorSelection::new(ranges, index(&value["main"])).unwrap()
}

fn check_selection(actual: &EditorSelection, expected: &Value, text: &str, name: &str) {
    let expected_ranges = expected["ranges"].as_array().unwrap();
    assert_eq!(expected["hasMain"], true);
    let expected_main = index(&expected["main"]);
    assert_eq!(
        actual.ranges().len(),
        expected_ranges.len(),
        "{name}: range count"
    );
    assert_eq!(actual.main_index(), expected_main, "{name}: primary range");
    for (actual, expected) in actual.ranges().iter().zip(expected_ranges) {
        let endpoints = [actual.anchor(), actual.head()];
        assert_eq!(
            endpoints,
            [index(&expected[0]), index(&expected[1])],
            "{name}"
        );
        for at in endpoints {
            assert!(
                text.is_char_boundary(at) && !splits_crlf(text, at),
                "{name}: {at}"
            );
        }
        assert_eq!(
            actual.assoc(),
            read_assoc(&expected[2]),
            "{name}: association"
        );
        assert_eq!(
            actual.goal_column(),
            expected[3].as_f64(),
            "{name}: goal column"
        );
        assert_eq!(
            actual.bidi_level().map(u64::from),
            expected[4].as_u64(),
            "{name}: bidi level"
        );
        assert_eq!(
            actual.undirectional(),
            expected[5] == true,
            "{name}: direction flag"
        );
    }
}

#[test]
fn blocked_line_moves_match_pinned_edits_and_selection() {
    for line in FIXTURE.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(read_selection(&row["before"])),
            Extension::group([
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                READ_ONLY.of(row["readOnly"] == true),
                editor_line_extension(),
            ]),
        )
        .unwrap();
        let transaction = match row["direction"].as_str().unwrap() {
            "up" => commands::move_line_up(&state),
            "down" => commands::move_line_down(&state),
            _ => panic!("{name}: invalid direction"),
        };
        if row["after"]["hasMain"] == false {
            assert!(
                matches!(transaction, Err(EditError::InvalidSelection)),
                "{name}"
            );
            assert_eq!(state.text().as_str(), source);
            continue;
        }
        let transaction = transaction.unwrap();
        assert_eq!(transaction.is_some(), row["handled"] == true, "{name}");
        assert_eq!(state.text().as_str(), source, "{name}: before dispatch");
        check_selection(state.selection(), &row["before"], source, name);
        if let Some(transaction) = transaction {
            let edits: Vec<_> = transaction
                .changes()
                .changes()
                .map(|(range, insert)| json!([range.start, range.end, insert]))
                .collect();
            assert_eq!(json!(edits), row["edits"], "{name}: edits");
            assert_eq!(transaction.user_event(), row["event"].as_str(), "{name}");
            assert_eq!(
                transaction.scroll_into_view(),
                row["scroll"] == true,
                "{name}"
            );
            state.update(transaction).unwrap();
            let expected = row["text"].as_str().unwrap();
            assert_eq!(state.text().as_str(), expected, "{name}: text");
            check_selection(state.selection(), &row["after"], expected, name);
        }
    }
}
