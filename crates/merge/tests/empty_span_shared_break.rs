//! Replay changed lines from SHA-512-pinned @codemirror/merge 6.13.0.

use codemirror_merge::{
    DiffChange, DiffOverride, MergeView, MergeViewConfig, Side, merge_change_paint,
};
use codemirror_state::EditorState;
use serde_json::{Value, json};

#[test]
fn an_empty_span_at_shared_lf_does_not_paint_the_blank_line() {
    replay("\n");
}

#[test]
fn an_empty_span_at_shared_crlf_does_not_paint_the_blank_line() {
    replay("\r\n");
}

fn replay(separator: &str) {
    for line in include_str!("fixtures/merge_empty_span_shared_break.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["separator"] != separator {
            continue;
        }
        let name = row["name"].as_str().unwrap();
        let raw = ["a", "b"].map(|key| row[key].as_str().unwrap());
        let [a, b] = raw.map(EditorState::new);
        let config = MergeViewConfig::default();
        let view = if let Some(spans) = row["override"].as_array() {
            let spans: Vec<_> = spans
                .iter()
                .map(|s| DiffChange {
                    a: byte(&s[0])..byte(&s[1]),
                    b: byte(&s[2])..byte(&s[3]),
                })
                .collect();
            MergeView::new_with_override(a, b, config, DiffOverride::new(move |_, _| spans.clone()))
        } else {
            MergeView::new(a, b, config)
        }
        .unwrap();
        for (i, side) in [Side::A, Side::B].into_iter().enumerate() {
            let state = view.state(side);
            assert_eq!(state.text().as_str(), raw[i], "{name}: unchanged bytes");
            let pane = &row["panes"][i];
            let viewport = byte(&pane["viewport"][0])..byte(&pane["viewport"][1]);
            let paint = merge_change_paint(state, viewport, true).unwrap().unwrap();
            assert_eq!(json!(paint.lines), pane["lines"], "{name}: side {side:?}");
        }
        let ranges: Vec<_> = view
            .chunks()
            .iter()
            .map(|chunk| {
                let [a, b] = [Side::A, Side::B].map(|side| chunk.range(side));
                [a.start, a.end, b.start, b.end]
            })
            .collect();
        assert_eq!(json!(ranges), row["ranges"], "{name}: chunk ranges");
    }
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
