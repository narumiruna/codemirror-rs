//! Line and EOF geometry captured from SHA-512-pinned @codemirror/merge 6.13.0.

use std::ops::Range;

use codemirror_merge::{
    Chunk, DiffChange, DiffConfig, MergeView, MergeViewConfig, Side, diff, presentable_diff,
};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/merge_chunk_text_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn input(row: &Value) -> [Text; 2] {
    [&row["a"], &row["b"]].map(|input| {
        if let Some(lines) = input.as_array() {
            let lines: Vec<_> = lines.iter().map(|line| line.as_str().unwrap()).collect();
            Text::from_lines(&lines)
        } else {
            Text::new(input.as_str().unwrap())
        }
    })
}

fn coords(a: Range<usize>, b: Range<usize>) -> [usize; 4] {
    [a.start, a.end, b.start, b.end]
}

fn spans(changes: impl IntoIterator<Item = DiffChange>) -> Vec<[usize; 4]> {
    changes.into_iter().map(|ch| coords(ch.a, ch.b)).collect()
}

fn geometry(chunks: &[Chunk]) -> Value {
    json!(
        chunks
            .iter()
            .map(|ch| json!({
                "range": coords(ch.range(Side::A), ch.range(Side::B)),
                "changes": spans(ch.absolute_changes()),
                "precise": ch.precise(),
            }))
            .collect::<Vec<_>>()
    )
}

fn edit(text: &Text, needle: &str, insert: &str) -> ChangeSet {
    let at = text.as_str().find(needle).unwrap();
    ChangeSet::single(Change::new(at..at + needle.len(), insert)).unwrap()
}

#[test]
fn raw_diff_controls_match_before_chunk_grouping() {
    for row in cases() {
        let mut docs = input(&row);
        for step in row["steps"].as_array().unwrap() {
            if let Some(replacement) = step["edit"].as_array() {
                let doc = &mut docs[usize::from(replacement[0] == "B")];
                edit(
                    doc,
                    replacement[1].as_str().unwrap(),
                    replacement[2].as_str().unwrap(),
                )
                .apply_to(doc)
                .unwrap();
            }
            let [a, b] = docs.each_ref().map(Text::as_str);
            let name = &row["name"];
            assert_eq!(json!(spans(diff(a, b).changes)), step["raw"], "{name}: raw");
            assert_eq!(
                json!(spans(presentable_diff(a, b).changes)),
                step["display"],
                "{name}: presentable"
            );
        }
    }
}

#[test]
fn build_and_update_use_recorded_line_boundaries() {
    for row in cases() {
        let name = &row["name"];
        let [mut a, mut b] = input(&row);
        let mut chunks = Chunk::build(&a, &b);
        let mut pair = MergeView::new(
            EditorState::from_text(a.clone()),
            EditorState::from_text(b.clone()),
            MergeViewConfig::default(),
        )
        .unwrap();
        for step in row["steps"].as_array().unwrap() {
            if let Some(replacement) = step["edit"].as_array() {
                let (side, text) = if replacement[0] == "A" {
                    (Side::A, &mut a)
                } else {
                    (Side::B, &mut b)
                };
                let changes = edit(
                    text,
                    replacement[1].as_str().unwrap(),
                    replacement[2].as_str().unwrap(),
                );
                let desc = changes.desc(text.len()).unwrap();
                changes.apply_to(text).unwrap();
                chunks = Chunk::update(&chunks, &a, &b, side, &desc, DiffConfig::default());
                pair.dispatch(side, Transaction::new(changes)).unwrap();
            }
            let expected = &step["chunks"];
            assert_eq!(&geometry(&chunks), expected, "{name}: {}", step["edit"]);
            assert_eq!(
                &geometry(pair.chunks()),
                expected,
                "{name}: session {}",
                step["edit"]
            );
        }
    }
}
