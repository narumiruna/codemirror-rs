//! Chunk edit thresholds from SHA-512-verified @codemirror/merge 6.13.0.

use codemirror_merge::{
    Chunk, DiffChange, DiffConfig, DiffOverride, Side, UnifiedMergeConfig, diff,
    original_doc_change_effect, presentable_diff, unified_merge_state, unified_merge_view,
};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn chunk_edit_size_counts_crlf_as_one_utf16_unit() {
    let config = DiffConfig::default();
    let diff_override = DiffOverride::new(|a, b| diff(a, b).changes);
    for line in include_str!("fixtures/merge_chunk_logical_edit_size.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let a = Text::new(row["a"].as_str().unwrap());
        let b = Text::new(row["b"].as_str().unwrap());
        let expected = &row["chunks"];
        assert_eq!(
            changes(presentable_diff(a.as_str(), b.as_str()).changes),
            row["raw"],
            "{name}: raw string display diff"
        );
        assert_eq!(
            &geometry(&Chunk::build(&a, &b)),
            expected,
            "{name}: fresh chunks"
        );
        assert_eq!(
            &geometry(&Chunk::build_with_override(&a, &b, &diff_override).unwrap()),
            expected,
            "{name}: fresh override chunks"
        );
        for (index, side, before) in [(0, Side::A, &b), (1, Side::B, &a)] {
            let spec = &row["edits"][index];
            let [from, to] = [0, 1].map(|i| usize::try_from(spec[i].as_u64().unwrap()).unwrap());
            let edit = ChangeSet::single(Change::new(from..to, spec[2].as_str().unwrap())).unwrap();
            let desc = edit.desc(before.len()).unwrap();
            assert_eq!(
                &geometry(&Chunk::update(&[], &a, &b, side, &desc, config)),
                expected,
                "{name}: incremental {side:?}"
            );
            assert_eq!(
                &geometry(
                    &Chunk::update_with_override(&[], &a, &b, side, &desc, &diff_override).unwrap()
                ),
                expected,
                "{name}: incremental override {side:?}"
            );
            let mut state = EditorState::with_extensions(
                before.as_str(),
                unified_merge_view(UnifiedMergeConfig::new(before.clone())),
            )
            .unwrap();
            let tx = match side {
                Side::A => Transaction::default()
                    .with_effects([original_doc_change_effect(&state, edit).unwrap()]),
                Side::B => Transaction::new(edit),
            };
            state.update(tx).unwrap();
            let merge = unified_merge_state(&state).unwrap().unwrap();
            assert_eq!(
                &geometry(merge.chunks()),
                expected,
                "{name}: unified {side:?}"
            );
            assert_eq!(merge.original(), &a, "{name}: original bytes");
            assert_eq!(state.text(), &b, "{name}: editor bytes");
        }
    }
}

fn changes(changes: impl IntoIterator<Item = DiffChange>) -> Value {
    json!(
        changes
            .into_iter()
            .map(|ch| [ch.a.start, ch.a.end, ch.b.start, ch.b.end])
            .collect::<Vec<_>>()
    )
}

fn geometry(chunks: &[Chunk]) -> Value {
    json!(chunks.iter().map(|chunk| {
        let a = chunk.range(Side::A);
        let b = chunk.range(Side::B);
        json!({"ranges": [a.start, a.end, b.start, b.end], "changes": changes(chunk.absolute_changes())})
    }).collect::<Vec<_>>())
}
