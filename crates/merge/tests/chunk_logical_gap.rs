//! Chunk display ranges from SHA-512-verified @codemirror/merge 6.13.0.

use std::ops::Range;

use codemirror_merge::{Chunk, DiffChange, DiffConfig, MergeView, MergeViewConfig, Side};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

const SIDES: [Side; 2] = [Side::A, Side::B];

#[test]
fn chunk_display_gaps_count_crlf_as_one_utf16_unit() {
    for line in include_str!("fixtures/merge_chunk_logical_gap.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let [a, b] = texts(&row["raw"]);
        let diff = DiffConfig::default();
        let raw = diff.presentable_diff(a.as_str(), b.as_str());
        assert_eq!(
            changes(raw.changes),
            row["presentable"],
            "{name}: raw strings"
        );
        assert_eq!(
            geometry(&Chunk::build(&a, &b)),
            row["chunks"],
            "{name}: fresh chunks"
        );
        for step in row["steps"].as_array().unwrap() {
            let side = SIDES[number(&step["side"])];
            let [start, end] = [0, 1].map(|i| number(&step["edit"][i]));
            let edit = ChangeSet::single(Change::new(start..end, step["insert"].as_str().unwrap()))
                .unwrap();
            let [initial_a, initial_b] = texts(&step["initial"]);
            let lengths = [initial_a.len(), initial_b.len()];
            let old = Chunk::build(&initial_a, &initial_b);
            let info = edit.desc(lengths[number(&step["side"])]).unwrap();
            let updated = Chunk::update(&old, &a, &b, side, &info, diff);
            assert_eq!(
                geometry(&updated),
                row["chunks"],
                "{name}: standalone {side:?}"
            );

            let mut view = MergeView::new(
                EditorState::new(initial_a.as_str()),
                EditorState::new(initial_b.as_str()),
                MergeViewConfig {
                    revert_to: Some(side),
                    ..MergeViewConfig::default()
                },
            )
            .unwrap();
            view.dispatch(side, Transaction::new(edit)).unwrap();
            assert_eq!(
                geometry(view.chunks()),
                row["chunks"],
                "{name}: session {side:?}"
            );
            assert_eq!(view.state(Side::A).text(), &a, "{name}: A bytes after edit");
            assert_eq!(view.state(Side::B).text(), &b, "{name}: B bytes after edit");
            let peer = view.state(side.other()).text().clone();
            for _ in 0..view.chunks().len() {
                assert!(view.revert(0).unwrap(), "{name}: revert {side:?}");
            }
            assert!(view.chunks().is_empty(), "{name}: reverted chunks");
            assert_eq!(view.state(side).text(), &peer, "{name}: reverted bytes");
            assert_eq!(
                view.state(side.other()).text(),
                &peer,
                "{name}: source bytes"
            );
        }
    }
}

fn texts(value: &Value) -> [Text; 2] {
    [0, 1].map(|i| Text::new(value[i].as_str().unwrap()))
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn pair(a: Range<usize>, b: Range<usize>) -> [usize; 4] {
    [a.start, a.end, b.start, b.end]
}

fn changes(changes: impl IntoIterator<Item = DiffChange>) -> Value {
    json!(
        changes
            .into_iter()
            .map(|ch| pair(ch.a, ch.b))
            .collect::<Vec<_>>()
    )
}

fn geometry(chunks: &[Chunk]) -> Value {
    json!(
        chunks
            .iter()
            .map(|chunk| json!({
                "ranges": pair(chunk.range(Side::A), chunk.range(Side::B)),
                "changes": changes(chunk.absolute_changes()),
            }))
            .collect::<Vec<_>>()
    )
}
