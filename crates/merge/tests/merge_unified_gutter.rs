//! Replay Chromium gutter rows from SHA-512-verified @codemirror/merge 6.13.0.

use codemirror_merge::{
    UnifiedMergeConfig, UnifiedMergeGutterKind, UnifiedMergeGutterMarker, accept_chunk,
    get_original_doc, reject_chunk, unified_merge_gutter, unified_merge_view,
};
use codemirror_state::{Change, ChangeSet, EditError, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn unified_gutter_tracks_widget_and_text_rows_through_edits() {
    for line in include_str!("fixtures/merge_unified_gutter.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let original = Text::new(row["a"].as_str().unwrap());
        let config = UnifiedMergeConfig {
            gutter: row["gutter"].as_bool().unwrap_or(true),
            merge_controls: row["controls"].as_bool().unwrap_or(true),
            ..UnifiedMergeConfig::new(original)
        };
        let mut state =
            EditorState::with_extensions(row["b"].as_str().unwrap(), unified_merge_view(config))
                .unwrap();
        let inline = row["inline"].as_bool().unwrap_or(false);
        let check = |state: &EditorState, frame: &Value| {
            let from = byte(&frame["viewport"][0]);
            let to = byte(&frame["viewport"][1]);
            let markers = unified_merge_gutter(state, from..to, inline)
                .unwrap()
                .map(|plan| {
                    plan.into_iter()
                        .map(|marker| {
                            let kind = match marker.kind {
                                UnifiedMergeGutterKind::DeletedBlock => "deleted-block",
                                UnifiedMergeGutterKind::ChangedLine => "changed-line",
                                UnifiedMergeGutterKind::InlineChangedLine => "inline-changed-line",
                            };
                            json!([marker.position, kind])
                        })
                        .collect::<Vec<_>>()
                });
            assert_eq!(json!(markers), frame["markers"], "{name}: gutter markers");
            assert_eq!(state.text().as_str(), frame["editor"], "{name}: editor");
            assert_eq!(
                get_original_doc(state).unwrap().unwrap().as_str(),
                frame["original"],
                "{name}: original"
            );
        };
        check(&state, &row["frames"][0]);
        for (i, step) in row["steps"].as_array().into_iter().flatten().enumerate() {
            let tx = if let Some(insert) = step["insert"].as_str() {
                Transaction::new(ChangeSet::single(Change::new(0..0, insert)).unwrap())
            } else {
                let at = Some(byte(&step["at"]));
                match step["action"].as_str().unwrap() {
                    "accept" => accept_chunk(&state, at),
                    "reject" => reject_chunk(&state, at),
                    action => panic!("unexpected action: {action}"),
                }
                .unwrap()
                .expect("expected a chunk at the widget anchor")
            };
            state.update(tx).unwrap();
            check(&state, &row["frames"][i + 1]);
        }
    }
}

#[test]
fn unified_gutter_clips_rows_and_validates_byte_endpoints() {
    let state = EditorState::with_extensions(
        "😀\r\nnew one\r\nnew two\r\nend",
        unified_merge_view(UnifiedMergeConfig::new(Text::new(
            "😀\r\nold one\r\nold two\r\nend",
        ))),
    )
    .unwrap();
    let second = state.text().line(3).unwrap().range;
    assert_eq!(
        unified_merge_gutter(&state, second.clone(), false).unwrap(),
        Some(vec![UnifiedMergeGutterMarker {
            position: second.start,
            kind: UnifiedMergeGutterKind::ChangedLine,
        }])
    );
    let last = state.text().line(4).unwrap().range;
    assert_eq!(
        unified_merge_gutter(&state, last, false).unwrap(),
        Some(vec![])
    );
    for invalid in [
        1..8,
        5..8,
        0..5,
        0..100,
        std::ops::Range { start: 8, end: 6 },
    ] {
        assert_eq!(
            unified_merge_gutter(&state, invalid, false),
            Err(EditError::InvalidRange)
        );
    }
    assert_eq!(
        unified_merge_gutter(&EditorState::new("plain"), 0..5, false).unwrap(),
        None
    );
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
