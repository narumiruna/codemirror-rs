//! Plaintext deletion widgets captured from SHA-512-pinned @codemirror/merge 6.13.0.

use codemirror_merge::{
    MergeView, MergeViewConfig, Side, UnifiedMergeConfig, get_chunks, get_original_doc,
    original_doc_change_effect, unified_merge_deleted_block, unified_merge_expanded_deleted_block,
    unified_merge_state, unified_merge_view,
};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn deleted_blocks_match_pinned_chromium() {
    for line in include_str!("fixtures/merge_deleted_block.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let a = text(&row["a"]);
        let b = text(&row["b"]);
        let highlight = row["highlight"].as_bool().unwrap();
        let inline = row["inline"].as_bool().unwrap();
        let prefix = row["prefix"].as_str().unwrap();
        let mut state = EditorState::create_from_text(
            b.clone(),
            None,
            unified_merge_view(UnifiedMergeConfig::new(a.clone())),
        )
        .unwrap();
        let old = state.clone();
        if !prefix.is_empty() {
            let insert = ChangeSet::single(Change::new(0..0, prefix)).unwrap();
            let effect = original_doc_change_effect(&state, insert.clone()).unwrap();
            state
                .update(Transaction::new(insert).with_effects([effect]))
                .unwrap();
        }
        let (chunks, _) = get_chunks(&state).unwrap().unwrap();
        let original = get_original_doc(&state).unwrap().unwrap();
        let blocks: Vec<_> = (0..chunks.len())
            .map(|index| {
                let block = unified_merge_deleted_block(&state, index, highlight, inline)
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    unified_merge_expanded_deleted_block(&state, index, highlight, inline),
                    Ok(Some(block.clone())),
                    "{name}: the expanded plan has the same rows without a gap"
                );
                let lines: Vec<_> = block
                    .lines
                    .into_iter()
                    .map(|line| {
                        let text = original.slice(line.range.clone()).unwrap();
                        let changed: Vec<_> = line
                            .changed
                            .into_iter()
                            .map(|span| [span.start, span.end])
                            .collect();
                        json!({"range": [line.range.start, line.range.end], "text": text, "changed": changed})
                    })
                    .collect();
                json!({"at": block.at, "lines": lines})
            })
            .collect();
        assert_eq!(json!(blocks), row["blocks"], "{name}");
        assert_eq!(original.as_str(), format!("{prefix}{}", a.as_str()));
        assert_eq!(state.text().as_str(), format!("{prefix}{}", b.as_str()));
        assert_eq!(old.text(), &b);
        assert!(
            unified_merge_deleted_block(&state, chunks.len(), highlight, inline)
                .unwrap()
                .is_none()
        );
    }
}

fn text(input: &Value) -> Text {
    if let Some(lines) = input.as_array() {
        let lines: Vec<_> = lines.iter().map(|line| line.as_str().unwrap()).collect();
        Text::from_lines(&lines)
    } else {
        Text::new(input.as_str().unwrap())
    }
}

#[test]
fn deleted_block_plan_is_unified_only_and_independent_of_controls() {
    let a = EditorState::new("long enough original X");
    let b = EditorState::new("long enough original Y");
    let pair = MergeView::new(a.clone(), b.clone(), MergeViewConfig::default()).unwrap();
    for state in [&a, &b, pair.state(Side::A), pair.state(Side::B)] {
        assert!(
            unified_merge_deleted_block(state, 0, true, false)
                .unwrap()
                .is_none()
        );
    }
    let config = UnifiedMergeConfig {
        merge_controls: false,
        ..UnifiedMergeConfig::new(a.text().clone())
    };
    let state =
        EditorState::with_extensions(b.text().as_str(), unified_merge_view(config)).unwrap();
    assert_eq!(
        unified_merge_state(&state)
            .unwrap()
            .unwrap()
            .controls()
            .count(),
        0
    );
    let block = unified_merge_deleted_block(&state, 0, true, false)
        .unwrap()
        .unwrap();
    assert_eq!(block.lines.len(), 1);
}
