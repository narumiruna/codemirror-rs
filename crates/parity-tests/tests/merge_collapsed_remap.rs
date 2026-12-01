//! Replay the pinned merge state field without DOM layout. All ranges are original bytes.

use codemirror_rs::{
    Change, ChangeSet, EditorState, Text, Transaction,
    merge::{
        CollapseConfig, Side, UnifiedMerge, UnifiedMergeConfig, original_doc_change_effect,
        unified_merge_state, unified_merge_view,
    },
};
use serde_json::{Value, json};

#[test]
fn unified_collapse_remaps_partial_ranges_like_pinned_merge() {
    for line in include_str!("fixtures/merge_collapsed_remap.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let mut state = state(
            case["a"].as_str().unwrap(),
            case["b"].as_str().unwrap(),
            case["margin"].as_u64().map_or(0, |n| n.try_into().unwrap()),
        );
        assert_eq!(snapshot(&state), case["initial"], "{name}: initial");
        let steps = case["steps"].as_array().unwrap();
        let expected = case["oracle"].as_array().unwrap();
        assert_eq!(steps.len(), expected.len(), "{name}");
        for (step, expected) in steps.iter().zip(expected) {
            let tx = if let Some(at) = step["expand"].as_u64() {
                Transaction::default()
                    .with_effects([UnifiedMerge::expand_effect(at.try_into().unwrap())])
            } else {
                let insert = step["insert"].as_str().unwrap();
                let changes = changes(byte(&step["from"]), byte(&step["to"]), insert);
                match step["side"].as_str() {
                    Some("both") => edit_both(&state, changes),
                    Some("a") => Transaction::default()
                        .with_effects([original_doc_change_effect(&state, changes).unwrap()]),
                    Some("b") => Transaction::new(changes),
                    _ => panic!("{name}: unknown edit side: {step}"),
                }
            };
            state.update(tx).unwrap();
            assert_eq!(&snapshot(&state), expected, "{name}: {step}");
            assert_chunks_apply(&state, name);
        }
    }
}

fn assert_chunks_apply(state: &EditorState, name: &str) {
    let merge = unified_merge_state(state).unwrap().unwrap();
    let (a, b) = (merge.original(), state.text());
    let (mut into_a, mut into_b) = (a.clone(), b.clone());
    for chunk in merge.chunks().iter().rev() {
        into_a = chunk.apply(&into_a, b, Side::A).unwrap();
        into_b = chunk.apply(a, &into_b, Side::B).unwrap();
    }
    assert_eq!(&into_a, b, "{name}");
    assert_eq!(&into_b, a, "{name}");
}

#[test]
fn collapse_drops_a_mapped_endpoint_that_would_split_crlf() {
    let mut state = state("one\nold\nlast", "one\nnew\nlast", 0);
    state
        .update(edit_both(&state, changes(2, 7, "X\r")))
        .unwrap();
    assert_eq!(
        snapshot(&state),
        json!({
            "a": "onX\r\nlast", "b": "onX\r\nlast", "collapsed": [[5, 9]], "chunks": [],
        })
    );
}

fn state(a: &str, b: &str, margin: usize) -> EditorState {
    let mut config = UnifiedMergeConfig::new(Text::new(a));
    config.collapse_unchanged = Some(CollapseConfig {
        margin,
        min_size: 1,
    });
    EditorState::with_extensions(b, unified_merge_view(config)).unwrap()
}

fn edit_both(state: &EditorState, changes: ChangeSet) -> Transaction {
    let effect = original_doc_change_effect(state, changes.clone()).unwrap();
    Transaction::new(changes).with_effects([effect])
}

fn changes(from: usize, to: usize, insert: &str) -> ChangeSet {
    ChangeSet::single(Change::new(from..to, insert)).unwrap()
}

fn snapshot(state: &EditorState) -> Value {
    let merge = unified_merge_state(state).unwrap().unwrap();
    let collapsed: Vec<_> = merge
        .collapsed_ranges()
        .iter()
        .map(|r| [r.start, r.end])
        .collect();
    let chunks: Vec<_> = merge
        .chunks()
        .iter()
        .map(|chunk| {
            let (a, b) = (chunk.range(Side::A), chunk.range(Side::B));
            [a.start, a.end, b.start, b.end]
        })
        .collect();
    json!({"a": merge.original().as_str(), "b": state.text().as_str(), "collapsed": collapsed, "chunks": chunks})
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
