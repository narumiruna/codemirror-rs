//! Line comment selection from SHA-512-verified commands 6.11.2 and state 6.7.6.
//! Regenerate: `node crates/parity-tests/tests/fixtures/commands_line_comment_selection.mjs <archives>`.

use std::sync::Arc;

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditorSelection, EditorState, Extension, READ_ONLY, Text,
    commands::{CommentMode, CommentStyle, CommentTokens, comment_with_language_data},
    language::{LanguageData, language_data_provider},
    line_projection::{editor_line_extension, splits_crlf},
};
use serde_json::{Value, json};

type RangeFields = (usize, usize, i8, Option<f64>, Option<u8>, bool);

fn selection(value: &Value) -> EditorSelection {
    let ranges: Vec<RangeFields> = serde_json::from_value(value["ranges"].clone()).unwrap();
    EditorSelection::new(
        ranges
            .into_iter()
            .map(|(anchor, head, assoc, goal, bidi, undirectional)| {
                if undirectional {
                    EditorSelection::undirectional_range(anchor, head)
                } else {
                    let assoc = match assoc {
                        -1 => Some(Assoc::Before),
                        0 => None,
                        1 => Some(Assoc::After),
                        _ => panic!("invalid association: {assoc}"),
                    };
                    EditorSelection::range(anchor, head, goal, bidi, assoc)
                }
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
                range.undirectional(),
            )
        })
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

#[test]
fn line_comment_preserves_caret_and_range_metadata() {
    for line in include_str!("fixtures/commands_line_comment_selection.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(selection(&row["before"])),
            Extension::group([
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                READ_ONLY.of(row["readOnly"] == true),
                editor_line_extension(),
                language_data_provider(|_, _, _| {
                    vec![Arc::new(LanguageData::default().with(
                        "commentTokens",
                        CommentTokens {
                            line: Some("//"),
                            block: None,
                        },
                    ))]
                }),
            ]),
        )
        .unwrap();
        let (mode, style) = match row["command"].as_str().unwrap() {
            "toggleComment" => (CommentMode::Toggle, CommentStyle::PreferLine),
            "toggleLineComment" => (CommentMode::Toggle, CommentStyle::Line),
            "lineComment" => (CommentMode::Comment, CommentStyle::Line),
            command => panic!("unknown command: {command}"),
        };
        let edit = comment_with_language_data(&state, mode, style).unwrap();
        assert_eq!(edit.is_some(), row["handled"] == true, "{name}");
        assert_eq!(state.text().as_str(), source, "{name}: before acceptance");
        assert_eq!(snapshot(state.selection()), row["before"], "{name}: input");
        if let Some(edit) = edit {
            let edits: Vec<_> = edit
                .changes()
                .changes()
                .map(|(range, insert)| {
                    for at in [range.start, range.end] {
                        assert!(!splits_crlf(source, at), "{name}: {at}");
                    }
                    json!([range.start, range.end, insert])
                })
                .collect();
            assert_eq!(json!(edits), row["edits"], "{name}: edits");
            assert_eq!(edit.user_event(), row["event"].as_str(), "{name}");
            assert_eq!(edit.scroll_into_view(), row["scroll"] == true, "{name}");
            assert_eq!(
                edit.selection().is_some(),
                row["explicitSelection"] == true,
                "{name}"
            );
            if let Some(selection) = edit.selection() {
                assert_eq!(
                    snapshot(selection),
                    row["after"],
                    "{name}: planned selection"
                );
            }
            assert!(state.apply(edit).unwrap().is_some(), "{name}: accepted");
            assert_eq!(
                state.text().as_str(),
                row["text"].as_str().unwrap(),
                "{name}"
            );
            assert_eq!(
                snapshot(state.selection()),
                row["after"],
                "{name}: accepted selection"
            );
        }
    }
}
