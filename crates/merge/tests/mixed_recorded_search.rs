//! Chunk ranges from SHA-512-verified @codemirror/merge 6.13.0.

use codemirror_merge::{
    Chunk, DiffChange, DiffConfig, Side, UnifiedMergeConfig, accept_chunk, get_chunks,
    get_original_doc, original_doc_change_effect, reject_chunk, unified_merge_view,
};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn search_projects_mixed_recorded_endings_without_losing_bytes() {
    for line in include_str!("fixtures/merge_mixed_recorded_search.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let [a, b] = docs(&row["raw"]);
        let config = DiffConfig::default();
        assert_eq!(
            spans(config.diff(a.as_str(), b.as_str()).changes.into_iter()),
            row["rawDiff"],
            "{name}: raw diff"
        );
        let chunks = Chunk::build(&a, &b);
        assert_eq!(snapshot(&chunks), row["chunks"], "{name}: fresh");

        for (i, side) in [Side::A, Side::B].into_iter().enumerate() {
            let update = &row["updates"][i];
            let [old_a, old_b] = docs(&update["before"]);
            let old_len = if side == Side::A {
                old_a.len()
            } else {
                old_b.len()
            };
            let [from, to] =
                [0, 1].map(|j| update["edit"][j].as_u64().unwrap().try_into().unwrap());
            let insert = update["edit"][2].as_str().unwrap();
            let edit = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            let old_chunks = Chunk::build(&old_a, &old_b);
            assert_eq!(
                snapshot(&Chunk::update(
                    &old_chunks,
                    &a,
                    &b,
                    side,
                    &edit.desc(old_len).unwrap(),
                    config,
                )),
                row["chunks"],
                "{name}: standalone update {side:?}"
            );

            let mut state = unified(old_a, &old_b);
            let tr = if side == Side::A {
                Transaction::default()
                    .with_effects([original_doc_change_effect(&state, edit).unwrap()])
            } else {
                Transaction::new(edit)
            };
            state.update(tr).unwrap();
            assert_eq!(get_original_doc(&state).unwrap().unwrap(), a, "{name}");
            assert_eq!(state.text(), &b, "{name}");
            assert_eq!(
                snapshot(&get_chunks(&state).unwrap().unwrap().0),
                row["chunks"],
                "{name}: unified update {side:?}"
            );
        }

        let state = unified(a.clone(), &b);
        let at = Some(chunks[0].range(Side::B).start);
        let mut accepted = state.clone();
        accepted
            .update(accept_chunk(&state, at).unwrap().unwrap())
            .unwrap();
        assert_eq!(
            get_original_doc(&accepted).unwrap().unwrap(),
            b,
            "{name}: accept bytes"
        );
        assert!(
            get_chunks(&accepted).unwrap().unwrap().0.is_empty(),
            "{name}: accept chunks"
        );
        let mut rejected = state.clone();
        rejected
            .update(reject_chunk(&state, at).unwrap().unwrap())
            .unwrap();
        assert_eq!(rejected.text(), &a, "{name}: reject bytes");
        assert!(
            get_chunks(&rejected).unwrap().unwrap().0.is_empty(),
            "{name}: reject chunks"
        );
    }
}

fn docs(raw: &Value) -> [Text; 2] {
    [0, 1].map(|i| Text::new(raw[i].as_str().unwrap()))
}

fn unified(a: Text, b: &Text) -> EditorState {
    EditorState::with_extensions(b.as_str(), unified_merge_view(UnifiedMergeConfig::new(a)))
        .unwrap()
}

fn snapshot(chunks: &[Chunk]) -> Value {
    let chunks: Vec<_> = chunks
        .iter()
        .map(|chunk| {
            let (a, b) = (chunk.range(Side::A), chunk.range(Side::B));
            json!({
                "ranges": [a.start, a.end, b.start, b.end],
                "changes": spans(chunk.absolute_changes()),
                "precise": chunk.precise(),
            })
        })
        .collect();
    json!(chunks)
}

fn spans(changes: impl Iterator<Item = DiffChange>) -> Value {
    json!(
        changes
            .map(|c| [c.a.start, c.a.end, c.b.start, c.b.end])
            .collect::<Vec<_>>()
    )
}
