//! Coarse search threshold replay from SHA-512-verified @codemirror/merge 6.13.0.

use codemirror_merge::{Chunk, DiffChange, DiffConfig, MergeView, MergeViewConfig, Side};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn chunk_coarse_seed_floor_uses_logical_utf16_units() {
    for line in include_str!("fixtures/merge_chunk_coarse_seed_floor.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let [a, b] = ["a", "b"].map(|key| Text::new(row[key].as_str().unwrap()));
        let config = DiffConfig {
            scan_limit: number(&row["scanLimit"]),
        };
        let raw = config.presentable_diff(a.as_str(), b.as_str());
        assert!(!raw.precise, "{name}");
        assert_eq!(ranges(raw.changes), row["raw"], "{name}: raw string diff");
        let expected = &row["chunks"];
        assert_eq!(
            &geometry(&Chunk::build_with_config(&a, &b, config)),
            expected,
            "{name}: fresh chunks"
        );

        for (index, side, before, after) in [(0, Side::A, &b, &a), (1, Side::B, &a, &b)] {
            let [from, to, new_end] = [0, 1, 2].map(|i| number(&row["edits"][index][i]));
            let insert = after.slice(from..new_end).unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            let desc = changes.desc(before.len()).unwrap();
            assert_eq!(
                &geometry(&Chunk::update(&[], &a, &b, side, &desc, config)),
                expected,
                "{name}: standalone update {side:?}"
            );

            let state = EditorState::new(before.as_str());
            let mut view = MergeView::new(
                state.clone(),
                state,
                MergeViewConfig {
                    diff_config: config,
                    ..Default::default()
                },
            )
            .unwrap();
            view.dispatch(side, Transaction::new(changes)).unwrap();
            assert_eq!(view.state(Side::A).text(), &a, "{name}: original bytes");
            assert_eq!(view.state(Side::B).text(), &b, "{name}: editor bytes");
            assert_eq!(
                &geometry(view.chunks()),
                expected,
                "{name}: side-by-side update {side:?}"
            );
        }
    }
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn ranges(changes: impl IntoIterator<Item = DiffChange>) -> Value {
    json!(
        changes
            .into_iter()
            .map(|ch| [ch.a.start, ch.a.end, ch.b.start, ch.b.end])
            .collect::<Vec<_>>()
    )
}

fn geometry(chunks: &[Chunk]) -> Value {
    json!(
        chunks
            .iter()
            .map(|chunk| {
                let (a, b) = (chunk.range(Side::A), chunk.range(Side::B));
                json!({
                    "ranges": [a.start, a.end, b.start, b.end],
                    "changes": ranges(chunk.absolute_changes()),
                    "precise": chunk.precise(),
                })
            })
            .collect::<Vec<_>>()
    )
}
