//! Inline merge plans captured from SHA-512-pinned @codemirror/merge 6.13.0.

use codemirror_merge::{
    Side, UnifiedMergeConfig, get_chunks, inline_merge_chunk, unified_merge_view,
};
use codemirror_state::{EditorState, Text};
use serde_json::{Value, json};

#[test]
fn inline_merge_respects_explicit_text_lines() {
    for line in include_str!("fixtures/merge_inline_text_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let a = text(&row["a"]);
        let b = text(&row["b"]);
        let state = EditorState::create_from_text(
            b,
            None,
            unified_merge_view(UnifiedMergeConfig::new(a.clone())),
        )
        .unwrap();
        let (chunks, _) = get_chunks(&state).unwrap().unwrap();
        assert_eq!(chunks.len(), 1, "{name}");
        let chunk = &chunks[0];
        let ra = chunk.range(Side::A);
        let rb = chunk.range(Side::B);
        assert_eq!(
            json!([ra.start, ra.end, rb.start, rb.end]),
            row["ranges"],
            "{name}"
        );
        let edits: Vec<_> = chunk
            .absolute_changes()
            .map(|edit| [edit.a.start, edit.a.end, edit.b.start, edit.b.end])
            .collect();
        assert_eq!(json!(edits), row["changes"], "{name}");

        let inline = inline_merge_chunk(&state, 0).unwrap().map(|plan| {
            let deleted: Vec<_> = plan
                .deleted
                .into_iter()
                .map(|d| {
                    let text = a.slice(d.original.clone()).unwrap();
                    json!({"at": d.at, "original": [d.original.start, d.original.end], "text": text})
                })
                .collect();
            let changed: Vec<_> = plan.changed.into_iter().map(|r| [r.start, r.end]).collect();
            json!({"lines": plan.lines, "deleted": deleted, "changed": changed})
        });
        assert_eq!(json!(inline), row["inline"], "{name}");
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
