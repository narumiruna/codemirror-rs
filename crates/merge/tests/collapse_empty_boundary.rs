//! Zero-width chunk expansion from SHA-512-verified @codemirror/merge 6.13.0.

use std::sync::Arc;

use codemirror_merge::{CollapseConfig, MergeView, MergeViewConfig, Side, get_chunks};
use codemirror_state::EditorState;
use serde_json::{Value, json};

const SIDES: [Side; 2] = [Side::A, Side::B];

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn hidden(view: &MergeView) -> Value {
    json!(SIDES.map(|side| {
        view.projection()
            .collapsed_ranges(side)
            .iter()
            .map(|range| [range.start, range.end])
            .collect::<Vec<_>>()
    }))
}

#[test]
fn collapse_expansion_at_an_empty_chunk_start_matches_pinned_merge() {
    for line in include_str!("fixtures/merge_collapse_empty_boundary.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let docs = [0, 1].map(|i| row["docs"][i].as_str().unwrap());
        let mut view = MergeView::new(
            EditorState::new(docs[0]),
            EditorState::new(docs[1]),
            MergeViewConfig::default(),
        )
        .unwrap();
        let before = get_chunks(view.state(Side::A)).unwrap().unwrap().0;
        assert_eq!(before.len(), 2, "{name}");
        for (i, round) in row["rounds"].as_array().unwrap().iter().enumerate() {
            view.reconfigure_collapse(Some(CollapseConfig {
                margin: number(&row["zero"]["margin"]),
                min_size: number(&row["zero"]["minSize"]),
            }));
            assert_eq!(hidden(&view), round["hidden"], "{name}: reset {i}");
            let step = &round["step"];
            let side = SIDES[number(&step["side"])];
            let at = number(&step["at"]);
            assert_eq!(view.chunks()[1].range(side).end, at, "{name}");
            assert_eq!(view.chunks()[1].range(side).is_empty(), i == 0, "{name}");
            assert!(view.expand(side, at), "{name}: round {i}");
            assert_eq!(hidden(&view), step["hidden"], "{name}: round {i}");
            assert!(!view.expand(side, at), "{name}: already expanded");
        }
        for (side, doc) in SIDES.into_iter().zip(docs) {
            assert_eq!(view.state(side).text().as_str(), doc, "{name}");
            let after = get_chunks(view.state(side)).unwrap().unwrap().0;
            assert!(Arc::ptr_eq(&before, &after), "{name}");
        }
    }
}
