//! Unified merge traces from SHA-512-verified @codemirror/merge 6.13.0.

use codemirror_merge::{
    Side, UnifiedMergeConfig, accept_chunk, reject_chunk, unified_merge_state, unified_merge_view,
};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn lf_search_and_actions() {
    replay(" LF");
}

#[test]
fn crlf_search_and_actions() {
    replay(" CRLF");
}

fn replay(ending: &str) {
    for row in include_str!("fixtures/merge_uniform_crlf_search.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["name"].as_str().unwrap().ends_with(ending))
    {
        let name = row["name"].as_str().unwrap();
        let a = row["a"].as_str().unwrap();
        let b = row["b"].as_str().unwrap();
        let at = row["at"].as_u64().unwrap().try_into().unwrap();
        let state = |doc| {
            EditorState::with_extensions(
                doc,
                unified_merge_view(UnifiedMergeConfig::new(Text::new(a))),
            )
            .unwrap()
        };
        let mut fresh = state(b);
        let mut edited = state(a);
        assert_eq!(snapshot(&fresh), row["initial"], "{name}: fresh chunks");
        edited
            .apply(Transaction::new(
                ChangeSet::single(Change::new(0..a.len(), b)).unwrap(),
            ))
            .unwrap();
        assert_eq!(snapshot(&edited), row["updated"], "{name}: updated chunks");

        fresh
            .apply(accept_chunk(&fresh, Some(at)).unwrap().unwrap())
            .unwrap();
        edited
            .apply(reject_chunk(&edited, Some(at)).unwrap().unwrap())
            .unwrap();
        assert_eq!(snapshot(&fresh), row["accepted"], "{name}: accepted");
        assert_eq!(snapshot(&edited), row["rejected"], "{name}: rejected");
    }
}

fn snapshot(state: &EditorState) -> Value {
    let merge = unified_merge_state(state).unwrap().unwrap();
    let chunks = merge
        .chunks()
        .iter()
        .map(|chunk| {
            let (a, b) = (chunk.range(Side::A), chunk.range(Side::B));
            json!({
                "range": [a.start, a.end, b.start, b.end],
                "changes": chunk.absolute_changes().map(|change| [
                    change.a.start, change.a.end, change.b.start, change.b.end,
                ]).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    json!({"a": merge.original().as_str(), "b": state.text().as_str(), "chunks": chunks})
}
