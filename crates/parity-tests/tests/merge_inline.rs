use codemirror_rs::{
    Change, ChangeSet, EditorState, Text, Transaction,
    merge::{
        UnifiedMergeConfig, get_chunks, inline_merge_chunk, original_doc_change_effect,
        unified_merge_view,
    },
};
use serde_json::{Value, json};

fn unified(a: &str, b: &str) -> EditorState {
    EditorState::with_extensions(b, unified_merge_view(UnifiedMergeConfig::new(Text::new(a))))
        .unwrap()
}

#[test]
fn inline_chunk_paint_matches_the_pinned_browser() {
    for line in include_str!("fixtures/merge_inline_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let state = unified(row["a"].as_str().unwrap(), row["b"].as_str().unwrap());
        let (chunks, _) = get_chunks(&state).unwrap().unwrap();
        let actual: Vec<_> = (0..chunks.len())
            .map(|index| {
                let Some(plan) = inline_merge_chunk(&state, index).unwrap() else {
                    return Value::Null;
                };
                json!({
                    "lines": plan.lines,
                    "changed": plan.changed.into_iter().map(|r| [r.start, r.end]).collect::<Vec<_>>(),
                    "removed": plan.deleted.into_iter().map(|d| [d.at, d.original.start, d.original.end]).collect::<Vec<_>>(),
                })
            })
            .collect();
        assert_eq!(json!(actual), row["chunks"], "{}", row["name"]);
        assert!(inline_merge_chunk(&state, chunks.len()).unwrap().is_none());
    }
}

#[test]
fn inline_plan_uses_current_state_and_original_byte_coordinates() {
    let mut state = unified("long 🦀 x value", "long 🦀 y value");
    let before = state.clone();
    assert!(inline_merge_chunk(&before, 0).unwrap().is_some());
    let prefix = ChangeSet::single(Change::new(0..0, "先\r\n")).unwrap();
    let effect = original_doc_change_effect(&state, prefix.clone()).unwrap();
    state
        .update(Transaction::new(prefix).with_effects([effect]))
        .unwrap();
    let first = inline_merge_chunk(&before, 0).unwrap().unwrap();
    let shifted = inline_merge_chunk(&state, 0).unwrap().unwrap();
    assert_eq!(first.lines, [0]);
    assert_eq!(shifted.lines, [5]);
    assert_eq!(shifted.deleted[0].at, first.deleted[0].at + 5);
    assert_eq!(shifted.deleted[0].original, 15..16);
    assert_eq!(shifted.changed.as_slice(), std::slice::from_ref(&(15..16)));
    assert!(
        inline_merge_chunk(&EditorState::new("standalone"), 0)
            .unwrap()
            .is_none()
    );
}
