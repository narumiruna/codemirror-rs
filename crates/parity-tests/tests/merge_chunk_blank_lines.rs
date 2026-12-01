//! Replay the SHA-512-verified @codemirror/merge 6.13.0 chunk grouping.

use codemirror_rs::{
    Change, ChangeSet, Text,
    merge::{Chunk, DiffConfig, Side},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/merge_chunk_blank_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn build_counts_a_crlf_blank_line_as_one_line() {
    for row in fixtures().filter(|row| row["edit"].is_null()) {
        let (a, b) = docs(&row);
        assert_chunks(&row, &a, &b, &Chunk::build(&a, &b));
    }
}

#[test]
fn updates_on_both_sides_keep_changes_across_one_crlf_blank_line_together() {
    for row in fixtures().filter(|row| !row["edit"].is_null()) {
        let (mut a, mut b) = docs(&row);
        let initial = Chunk::build(&a, &b);
        let edit = &row["edit"];
        let (side, target) = match edit["side"].as_str().unwrap() {
            "A" => (Side::A, &mut a),
            "B" => (Side::B, &mut b),
            _ => unreachable!(),
        };
        let pos = |i: usize| usize::try_from(edit["range"][i].as_u64().unwrap()).unwrap();
        let changes = ChangeSet::single(Change::new(
            pos(0)..pos(1),
            edit["insert"].as_str().unwrap(),
        ))
        .unwrap();
        let desc = changes.desc(target.len()).unwrap();
        changes.apply_to(target).unwrap();
        let chunks = Chunk::update(&initial, &a, &b, side, &desc, DiffConfig::default());
        assert_chunks(&row, &a, &b, &chunks);
    }
}

fn docs(row: &Value) -> (Text, Text) {
    (
        Text::new(row["a"].as_str().unwrap()),
        Text::new(row["b"].as_str().unwrap()),
    )
}

fn assert_chunks(row: &Value, a: &Text, b: &Text, chunks: &[Chunk]) {
    let name = row["name"].as_str().unwrap();
    let actual: Vec<_> = chunks
        .iter()
        .map(|chunk| {
            let (a_range, b_range) = (chunk.range(Side::A), chunk.range(Side::B));
            let changes: Vec<_> = chunk
                .changes()
                .iter()
                .map(|ch| [ch.a.start, ch.a.end, ch.b.start, ch.b.end])
                .collect();
            json!({"range": [a_range.start, a_range.end, b_range.start, b_range.end],
                "changes": changes, "precise": chunk.precise()})
        })
        .collect();
    assert_eq!(json!(actual), row["chunks"], "{name}");

    let (mut into_a, mut into_b) = (a.clone(), b.clone());
    for chunk in chunks.iter().rev() {
        into_a = chunk.apply(&into_a, b, Side::A).unwrap();
        into_b = chunk.apply(a, &into_b, Side::B).unwrap();
    }
    assert_eq!(&into_a, b, "{name}");
    assert_eq!(&into_b, a, "{name}");
}
