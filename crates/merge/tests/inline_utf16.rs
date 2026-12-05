//! Compare lossless plans to the pinned unified merge decoration builders.

use codemirror_merge::{
    DiffConfig, Side, UnifiedMergeGutterKind, inline_merge_chunk_utf16,
    unified_merge_block_paint_utf16, unified_merge_deleted_block_utf16, unified_merge_gutter_utf16,
    unified_merge_state_utf16, unified_merge_view_utf16,
};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput,
};
use serde_json::{Value, json};

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn bounds(range: std::ops::Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

#[test]
fn lossless_inline_geometry_matches_pinned_chunks_and_decorations() {
    for value in include_str!("fixtures/merge_inline_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(value).unwrap();
        let name = row["name"].as_str().unwrap();
        let original = text(&row["a"]);
        let draft = text(&row["b"]);
        let state = EditorState::new_with_extensions(
            TextInput::Text(&draft),
            EditorSelection::single(0, 0),
            unified_merge_view_utf16(original.clone(), DiffConfig::default()),
        )
        .unwrap();
        check_chunks(&state, &row["chunks"], name);
        check_viewports(&state, &row["viewports"], name);
        if let Some(after) = row["after"].as_object() {
            let insert: Vec<u16> = serde_json::from_value(after["insert"].clone()).unwrap();
            let changes = ChangeSet::of(
                draft.len(),
                [Change::new(0..0, state.to_text(&insert).unwrap())],
            )
            .unwrap();
            let edited = state.update(&changes, None).unwrap().state;
            let before = unified_merge_state_utf16(&state).unwrap().unwrap();
            let next = unified_merge_state_utf16(&edited).unwrap().unwrap();
            assert!(
                before
                    .chunks()
                    .last()
                    .unwrap()
                    .shares_changes_with(next.chunks().last().unwrap())
            );
            assert_eq!(next.original(), &original);
            check_chunks(&edited, &after["chunks"], name);
            check_viewports(&edited, &after["viewports"], name);
            check_chunks(&state, &row["chunks"], name);
        }
        assert_eq!(state.text(), &draft);
    }
}

fn check_chunks(state: &EditorState, expected: &Value, name: &str) {
    let merge = unified_merge_state_utf16(state).unwrap().unwrap();
    let expected = expected.as_array().unwrap();
    assert_eq!(merge.chunks().len(), expected.len(), "{name}");
    for (index, (chunk, expected)) in merge.chunks().iter().zip(expected).enumerate() {
        let [ra, rb] = [Side::A, Side::B].map(|side| chunk.range(side));
        assert_eq!(
            json!([ra.start, ra.end, rb.start, rb.end]),
            expected["ranges"],
            "{name}"
        );
        let spans: Vec<_> = chunk
            .absolute_changes()
            .map(|ch| [ch.a.start, ch.a.end, ch.b.start, ch.b.end])
            .collect();
        assert_eq!(json!(spans), expected["spans"], "{name}");
        let plan = inline_merge_chunk_utf16(state, index).unwrap().map(|plan| {
            let deleted: Vec<_> = plan
                .deleted
                .into_iter()
                .map(|item| {
                    let units: Vec<_> = merge
                        .original()
                        .iter_units(item.original.clone())
                        .unwrap()
                        .collect();
                    json!([item.at, item.original.start, item.original.end, units])
                })
                .collect();
            let changed: Vec<_> = plan.changed.into_iter().map(bounds).collect();
            json!({"lines": plan.lines, "deleted": deleted, "changed": changed})
        });
        assert_eq!(json!(plan), expected["plan"], "{name}");
        for (i, highlight) in [true, false].into_iter().enumerate() {
            let paint = unified_merge_block_paint_utf16(state, index, highlight, false).unwrap();
            let actual = paint.map(|p| {
                json!({
                    "lines": p.lines, "inserted": bounds(p.inserted),
                    "changed": p.changed.into_iter().map(bounds).collect::<Vec<_>>(),
                })
            });
            assert_eq!(json!(actual), expected["block"][i], "{name}: block paint");
        }
        if plan.is_some() {
            assert!(
                unified_merge_block_paint_utf16(state, index, true, true)
                    .unwrap()
                    .is_none()
            );
        }
        let block = unified_merge_deleted_block_utf16(state, index, true, true)
            .unwrap()
            .unwrap();
        assert_eq!(block.at, rb.start, "{name}");
        if plan.is_some() {
            assert!(block.lines.is_empty() && block.gap.is_none(), "{name}");
        } else {
            let fallback = unified_merge_deleted_block_utf16(state, index, true, false)
                .unwrap()
                .unwrap();
            assert_eq!(block, fallback, "{name}");
        }
    }
    assert!(
        inline_merge_chunk_utf16(state, expected.len())
            .unwrap()
            .is_none()
    );
}

fn check_viewports(state: &EditorState, viewports: &Value, name: &str) {
    for probe in viewports.as_array().unwrap() {
        let [from, to]: [usize; 2] = serde_json::from_value(probe[0].clone()).unwrap();
        let markers = unified_merge_gutter_utf16(state, from..to, true)
            .unwrap()
            .unwrap();
        let actual: Vec<_> = markers
            .into_iter()
            .map(|marker| {
                let kind = match marker.kind {
                    UnifiedMergeGutterKind::DeletedBlock => "deleted-block",
                    UnifiedMergeGutterKind::ChangedLine => "changed-line",
                    UnifiedMergeGutterKind::InlineChangedLine => "inline-changed-line",
                };
                json!([marker.position, kind])
            })
            .collect();
        assert_eq!(json!(actual), probe[1], "{name}, viewport {from}..{to}");
    }
    assert!(unified_merge_gutter_utf16(state, 0..state.text().len() + 1, true).is_err());
}

#[test]
fn lossless_inline_query_declines_without_unified_state() {
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(0, 0),
        Extension::default(),
    )
    .unwrap();
    assert!(inline_merge_chunk_utf16(&state, 0).unwrap().is_none());
    assert!(
        unified_merge_block_paint_utf16(&state, 0, true, true)
            .unwrap()
            .is_none()
    );
    assert!(
        unified_merge_gutter_utf16(&state, 0..1, true)
            .unwrap()
            .is_none()
    );
}
