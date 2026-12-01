//! Replay @codemirror/merge 6.13.0 display changes in UTF-8 byte coordinates.

use codemirror_merge::{Chunk, DiffChange, DiffOverride, Side, diff, presentable_diff};
use codemirror_state::Text;
use serde_json::{Value, json};

#[test]
fn a_word_shift_to_the_right_does_not_extend_the_line_scan_to_the_left() {
    for row in cases().filter(|row| row["override"].is_null()) {
        assert_snapshot(&row, None);
    }
}

#[test]
fn a_word_shift_to_the_left_does_not_extend_the_line_scan_to_the_right() {
    for row in cases().filter(|row| !row["override"].is_null()) {
        let changes: Vec<_> = serde_json::from_value::<Vec<[usize; 4]>>(row["override"].clone())
            .unwrap()
            .into_iter()
            .map(|[a, end_a, b, end_b]| DiffChange {
                a: a..end_a,
                b: b..end_b,
            })
            .collect();
        assert_snapshot(&row, Some(DiffOverride::new(move |_, _| changes.clone())));
    }
}

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/merge_display_line_budget.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn assert_snapshot(row: &Value, custom: Option<DiffOverride>) {
    let a = row["a"].as_str().unwrap();
    let b = row["b"].as_str().unwrap();
    let name = row["name"].as_str().unwrap();
    let doc_a = Text::new(a);
    let doc_b = Text::new(b);
    let (raw, display, chunks) = if let Some(custom) = custom {
        (
            custom.diff(a, b).unwrap(),
            custom.presentable_diff(a, b).unwrap(),
            Chunk::build_with_override(&doc_a, &doc_b, &custom).unwrap(),
        )
    } else {
        (
            diff(a, b),
            presentable_diff(a, b),
            Chunk::build(&doc_a, &doc_b),
        )
    };
    assert_eq!(json!(spans(raw.changes)), row["raw"], "{name}: raw");
    assert_eq!(
        json!(spans(display.changes)),
        row["display"],
        "{name}: display"
    );
    let chunks: Vec<_> = chunks
        .iter()
        .map(|chunk| {
            let a = chunk.range(Side::A);
            let b = chunk.range(Side::B);
            json!({
                "ranges": [a.start, a.end, b.start, b.end],
                "precise": chunk.precise(),
                "changes": spans(chunk.absolute_changes()),
            })
        })
        .collect();
    assert_eq!(json!(chunks), row["chunks"], "{name}: chunks");
}

fn spans(edits: impl IntoIterator<Item = DiffChange>) -> Vec<[usize; 4]> {
    edits
        .into_iter()
        .map(|edit| [edit.a.start, edit.a.end, edit.b.start, edit.b.end])
        .collect()
}
