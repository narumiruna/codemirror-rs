//! Stock deletion widget expansion captured from pinned @codemirror/merge 6.13.0.

use std::sync::Arc;

use codemirror_merge::{
    MergeDeletedBlock, UnifiedMergeConfig, get_chunks, get_original_doc,
    unified_merge_deleted_block, unified_merge_expanded_deleted_block, unified_merge_view,
};
use codemirror_state::{EditorState, Extension, PHRASES, Text};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/merge_deleted_gap.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn editor(row: &Value) -> EditorState {
    let count = row["count"].as_u64().unwrap();
    let ending = row["ending"].as_str().unwrap();
    let header = row["header"].as_bool().unwrap();
    let at_end = row["atEnd"].as_bool().unwrap();
    let mut lines = Vec::new();
    if header {
        lines.push("header".into());
    }
    lines.extend((0..count).map(|index| {
        if index == 1000 {
            String::new()
        } else {
            format!("old {index} 🍏")
        }
    }));
    let content_lf = row["contentLF"] == true;
    if content_lf {
        lines[0].push_str("\ncontinued 🍎");
        lines[1000] = "\nhidden continuation 🍋".into();
    }
    if !at_end {
        lines.push("tail".into());
    }
    let end = if at_end { "new" } else { "tail" };
    let b = if header {
        format!("header{ending}{end}")
    } else {
        end.into()
    };
    let original = if content_lf {
        Text::from_lines(&lines.iter().map(String::as_str).collect::<Vec<_>>())
    } else {
        Text::new(lines.join(ending))
    };
    let mut extensions = vec![unified_merge_view(UnifiedMergeConfig::new(original))];
    if row["translated"] == true {
        extensions.push(PHRASES.of(Arc::new(
            [("$ more lines".into(), "show $ deleted rows".into())].into(),
        )));
    }
    EditorState::with_extensions(&b, Extension::group(extensions)).unwrap()
}

fn summarize(block: &MergeDeletedBlock, original: &Text, expected: &Value) -> Value {
    let sample: Vec<_> = expected["sample"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let index = row[0].as_u64().unwrap() as usize;
            let line = &block.lines[index];
            let text = original.slice(line.range.clone()).unwrap();
            let changed = line
                .changed
                .first()
                .map(|range| original.slice(range.clone()).unwrap());
            json!([index, text, changed])
        })
        .collect();
    json!({"length": block.lines.len(), "sample": sample})
}

#[test]
fn initial_deleted_rows_match_stock_widget_at_document_start() {
    for row in cases().filter(|row| row["header"] == false) {
        let state = editor(&row);
        let original = get_original_doc(&state).unwrap().unwrap();
        let highlight = row["highlight"].as_bool().unwrap();
        let block = unified_merge_deleted_block(&state, 0, highlight, false)
            .unwrap()
            .unwrap();
        assert_eq!(block.at, row["at"].as_u64().unwrap() as usize);
        assert_eq!(
            block.lines.len(),
            row["initial"]["length"].as_u64().unwrap() as usize,
            "{}",
            row["name"]
        );
        assert_eq!(
            summarize(&block, &original, &row["initial"]),
            row["initial"],
            "{}",
            row["name"]
        );
        let gap = block.gap.as_ref().map_or(Value::Null, |gap| {
            assert_eq!(
                gap.original_lines,
                1001..(row["count"].as_u64().unwrap() as usize - 999)
            );
            json!({"index": gap.index, "label": gap.label})
        });
        assert_eq!(gap, row["gap"], "{}", row["name"]);
    }
}

#[test]
fn expanded_deleted_rows_match_stock_widget_without_editing() {
    for row in cases().filter(|row| row["header"] == false) {
        let state = editor(&row);
        let original = get_original_doc(&state).unwrap().unwrap();
        let chunks = get_chunks(&state).unwrap().unwrap().0;
        let highlight = row["highlight"].as_bool().unwrap();
        let compact = unified_merge_deleted_block(&state, 0, highlight, false)
            .unwrap()
            .unwrap();
        let full = unified_merge_expanded_deleted_block(&state, 0, highlight, false)
            .unwrap()
            .unwrap();
        assert_eq!(full.at, compact.at);
        assert!(full.gap.is_none());
        assert_eq!(
            summarize(&full, &original, &row["expanded"]),
            row["expanded"],
            "{}",
            row["name"]
        );
        assert_eq!(get_original_doc(&state).unwrap().unwrap(), original);
        assert!(Arc::ptr_eq(
            &chunks,
            &get_chunks(&state).unwrap().unwrap().0
        ));
        assert_eq!(
            unified_merge_deleted_block(&state, 0, highlight, false)
                .unwrap()
                .unwrap(),
            compact
        );
    }
}

#[test]
fn later_crlf_block_keeps_whole_original_rows() {
    // The pin sends absolute positions into a chunk-local slice. At a nonzero
    // start it splits a row and creates two extra rows. Native keeps byte-exact
    // rows and places the control at the corresponding original line break.
    let row = cases().find(|row| row["header"] == true).unwrap();
    assert_eq!(row["gap"]["index"], 1002);
    let state = editor(&row);
    let original = get_original_doc(&state).unwrap().unwrap();
    let compact = unified_merge_deleted_block(&state, 0, true, true)
        .unwrap()
        .unwrap();
    let full = unified_merge_expanded_deleted_block(&state, 0, true, true)
        .unwrap()
        .unwrap();
    assert_eq!(compact.at, 8);
    assert_eq!(full.at, compact.at);
    let gap = compact.gap.unwrap();
    assert_eq!(gap.index, 1000);
    assert_eq!(gap.original_lines, 1002..1004);
    assert_eq!(gap.label, row["gap"]["label"].as_str().unwrap());
    assert_eq!(compact.lines.len(), 2000);
    assert_eq!(full.lines.len(), 2002);
    assert_eq!(compact.lines[..gap.index], full.lines[..gap.index]);
    assert_eq!(
        compact.lines[gap.index..],
        full.lines[gap.index + gap.original_lines.len()..]
    );
    for (index, deleted) in full.lines.iter().enumerate() {
        let line = original.line(index + 2).unwrap();
        assert_eq!(deleted.range, line.range);
        if !deleted.range.is_empty() {
            assert_eq!(
                deleted.changed.as_slice(),
                std::slice::from_ref(&line.range)
            );
        }
    }
}
