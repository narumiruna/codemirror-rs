//! Replay block-comment commands from SHA-512-pinned commands 6.11.2 and state 6.7.6.
//! Run `node crates/parity-tests/tests/fixtures/commands_block_comment_recovery.mjs <archives>`.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, READ_ONLY, SelectionRange,
    Text,
    commands::{CommentMode, CommentStyle, CommentTokens, comment},
    line_projection::{editor_line_extension, splits_crlf},
};
use serde_json::{Value, json};

fn snapshot(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|range| [range.anchor(), range.head()])
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

fn check(row: &Value) {
    let name = row["name"].as_str().unwrap();
    let source = row["source"].as_str().unwrap();
    let ranges: Vec<[usize; 2]> = serde_json::from_value(row["before"]["ranges"].clone()).unwrap();
    let selection = EditorSelection::new(
        ranges
            .into_iter()
            .map(|[anchor, head]| SelectionRange::new(anchor, head))
            .collect(),
        serde_json::from_value(row["before"]["main"].clone()).unwrap(),
    )
    .unwrap();
    let mut state = EditorState::create_from_text(
        Text::new(source),
        Some(selection),
        Extension::group([
            ALLOW_MULTIPLE_SELECTIONS.of(true),
            READ_ONLY.of(row["readOnly"] == true),
            editor_line_extension(),
        ]),
    )
    .unwrap();
    let (mode, style) = match row["command"].as_str().unwrap() {
        "toggleComment" => (CommentMode::Toggle, CommentStyle::PreferLine),
        "toggleBlockComment" => (CommentMode::Toggle, CommentStyle::Block),
        "blockComment" => (CommentMode::Comment, CommentStyle::Block),
        "blockUncomment" => (CommentMode::Uncomment, CommentStyle::Block),
        command => panic!("unknown command: {command}"),
    };
    let open = row["block"]["open"].as_str().unwrap();
    let close = row["block"]["close"].as_str().unwrap();
    let transaction = comment(&state, mode, style, |_| CommentTokens {
        line: None,
        block: Some((open, close)),
    })
    .unwrap();
    assert_eq!(state.text().as_str(), source, "{name}: before applying");
    assert_eq!(snapshot(state.selection()), row["before"], "{name}: input");
    assert_eq!(
        transaction.is_some(),
        row["handled"] == true,
        "{name}: handled"
    );
    if let Some(transaction) = transaction {
        let edits: Vec<_> = transaction
            .changes()
            .changes()
            .map(|(range, insert)| {
                assert!(!splits_crlf(source, range.start), "{name}: edit start");
                assert!(!splits_crlf(source, range.end), "{name}: edit end");
                json!([range.start, range.end, insert])
            })
            .collect();
        assert_eq!(json!(edits), row["edits"], "{name}: edits");
        assert_eq!(
            transaction.user_event(),
            row["event"].as_str(),
            "{name}: event"
        );
        assert_eq!(
            transaction.scroll_into_view(),
            row["scroll"] == true,
            "{name}: scroll"
        );
        assert_eq!(
            transaction.selection().is_some(),
            row["explicitSelection"] == true,
            "{name}: explicit selection"
        );
        assert!(
            state.apply(transaction).unwrap().is_some(),
            "{name}: accepted"
        );
        assert_eq!(
            state.text().as_str(),
            row["text"].as_str().unwrap(),
            "{name}: text"
        );
        assert_eq!(
            snapshot(state.selection()),
            row["after"],
            "{name}: accepted selection"
        );
    }
}

#[test]
fn block_comment_commands_match_stock_marker_recovery() {
    for record in include_str!("fixtures/commands_block_comment_recovery.jsonl").lines() {
        check(&serde_json::from_str(record).unwrap());
    }
}

#[test]
fn block_uncomment_preserves_crlf_outside_marker_window() {
    for record in include_str!("fixtures/commands_block_comment_window.jsonl").lines() {
        check(&serde_json::from_str(record).unwrap());
    }
}
