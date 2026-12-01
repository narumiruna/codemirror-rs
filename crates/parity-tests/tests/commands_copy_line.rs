//! `copyLineUp` and `copyLineDown` from SHA-512-verified commands 6.11.2
//! and state 6.7.6, with the native policy for raw line endings.
//! Regenerate: `node crates/parity-tests/tests/fixtures/commands_copy_line.mjs <archives>`.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditorSelection, EditorState, Extension, READ_ONLY, Text,
    Transaction, commands,
    line_projection::{editor_line_extension, splits_crlf},
    transaction_filter,
};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/commands_copy_line.jsonl");

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn assoc(value: &Value) -> Option<Assoc> {
    match value.as_i64().unwrap() {
        -1 => Some(Assoc::Before),
        0 => None,
        1 => Some(Assoc::After),
        _ => panic!("invalid association: {value}"),
    }
}

fn selection(value: &Value) -> EditorSelection {
    let ranges = value["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let (anchor, head) = (byte(&r[0]), byte(&r[1]));
            if r[5] == true {
                EditorSelection::undirectional_range(anchor, head)
            } else {
                EditorSelection::range(
                    anchor,
                    head,
                    r[3].as_f64(),
                    r[4].as_u64().map(|n| n.try_into().unwrap()),
                    assoc(&r[2]),
                )
            }
        })
        .collect();
    EditorSelection::new(ranges, byte(&value["main"])).unwrap()
}

fn check_selection(actual: &EditorSelection, expected: &Value, source: &str, name: &str) {
    let expected = selection(expected);
    assert_eq!(
        actual, &expected,
        "{name}: selection positions and goal column"
    );
    for (actual, expected) in actual.ranges().iter().zip(expected.ranges()) {
        assert_eq!(actual.assoc(), expected.assoc(), "{name}: association");
        assert_eq!(
            actual.bidi_level(),
            expected.bidi_level(),
            "{name}: bidi level"
        );
        assert_eq!(
            actual.undirectional(),
            expected.undirectional(),
            "{name}: direction flag"
        );
        for at in [actual.anchor(), actual.head()] {
            assert!(
                source.is_char_boundary(at) && !splits_crlf(source, at),
                "{name}: {at}"
            );
        }
    }
}

#[test]
fn copy_line_matches_pinned_selection_mapping_and_acceptance() {
    for line in FIXTURE.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let direction = row["direction"].as_str().unwrap();
        let name = format!("{} ({direction})", row["name"].as_str().unwrap());
        let source = row["source"].as_str().unwrap();
        let veto = row["veto"] == true;
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(selection(&row["before"])),
            Extension::group([
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                READ_ONLY.of(row["readOnly"] == true),
                editor_line_extension(),
                if veto {
                    transaction_filter(|_, _| Ok(Transaction::default()))
                } else {
                    Extension::default()
                },
            ]),
        )
        .unwrap();
        let edit = match direction {
            "up" => commands::copy_line_up(&state),
            "down" => commands::copy_line_down(&state),
            _ => panic!("invalid copy direction: {direction}"),
        }
        .unwrap();
        assert_eq!(edit.is_some(), row["handled"] == true, "{name}");
        assert_eq!(state.text().as_str(), source, "{name}: before acceptance");
        check_selection(state.selection(), &row["before"], source, &name);
        if let Some(edit) = edit {
            assert_eq!(edit.user_event(), row["event"].as_str(), "{name}");
            assert_eq!(edit.scroll_into_view(), row["scroll"] == true, "{name}");
            let edits: Vec<_> = edit
                .changes()
                .changes()
                .map(|(r, insert)| {
                    for at in [r.start, r.end] {
                        assert!(
                            source.is_char_boundary(at) && !splits_crlf(source, at),
                            "{name}: {at}"
                        );
                    }
                    json!([r.start, r.end, insert])
                })
                .collect();
            assert_eq!(json!(edits), row["edits"], "{name}: edits");
            check_selection(
                edit.selection().unwrap(),
                &row["after"],
                row["text"].as_str().unwrap(),
                &name,
            );
            assert_eq!(
                state.apply(edit).unwrap().is_some(),
                !veto,
                "{name}: accepted edit"
            );
            let accepted = row["acceptedText"].as_str().unwrap();
            assert_eq!(state.text().as_str(), accepted, "{name}: accepted bytes");
            check_selection(state.selection(), &row["accepted"], accepted, &name);
        }
    }
}
