//! Replay partial-line collapse mapping from @codemirror/merge 6.13.0.

use codemirror_merge::{CollapseConfig, MergeView, MergeViewConfig, ProjectionRow, Side};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
use serde_json::{Value, json};

#[test]
fn side_by_side_retains_partial_ranges_for_hosts_but_not_fixed_rows() {
    for line in include_str!("fixtures/merge_collapse_partial.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let side = if case["edited"] == "a" {
            Side::A
        } else {
            Side::B
        };
        let [a, b] =
            [0, 1].map(|i| EditorState::new(case["initial"]["panes"][i]["doc"].as_str().unwrap()));
        let mut merge = MergeView::new(
            a,
            b,
            MergeViewConfig {
                collapse_unchanged: Some(CollapseConfig {
                    margin: number(&case["collapse"]["margin"]),
                    min_size: number(&case["collapse"]["minSize"]),
                }),
                ..MergeViewConfig::default()
            },
        )
        .unwrap();
        assert_eq!(snapshot(&merge), case["initial"], "{name}: initial");
        for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            if let Some(changes) = step["changes"].as_array() {
                let range = number(&changes[0])..number(&changes[1]);
                let change = Change::new(range, changes[2].as_str().unwrap());
                merge
                    .dispatch(side, Transaction::new(ChangeSet::single(change).unwrap()))
                    .unwrap();
            } else {
                let at = number(&step["expand"]);
                assert!(merge.expand(side, at), "{name}: expand at {at}");
                assert!(!merge.expand(side, at), "{name}: already expanded");
            }
            assert_eq!(snapshot(&merge), step["snapshot"], "{name}: step {i}");
            assert_fixed_rows(&merge);
        }
    }
}

fn snapshot(merge: &MergeView) -> Value {
    let panes = [Side::A, Side::B].map(|side| {
        let hidden: Vec<_> = merge
            .projection()
            .collapsed_ranges(side)
            .iter()
            .map(|range| [range.start, range.end])
            .collect();
        json!({"doc": merge.state(side).text().as_str(), "hidden": hidden})
    });
    let chunk_ranges: Vec<_> = merge
        .chunks()
        .iter()
        .map(|chunk| {
            let [a, b] = [Side::A, Side::B].map(|side| chunk.range(side));
            [a.start, a.end, b.start, b.end]
        })
        .collect();
    json!({"panes": panes, "chunkRanges": chunk_ranges})
}

fn assert_fixed_rows(merge: &MergeView) {
    let projection = merge.projection();
    assert_eq!(
        projection.rows(Side::A).len(),
        projection.rows(Side::B).len()
    );
    for side in [Side::A, Side::B] {
        let doc = merge.state(side).text();
        let lines: Vec<_> = projection
            .rows(side)
            .iter()
            .flat_map(|row| match row {
                ProjectionRow::Line { number, .. } => *number..number + 1,
                ProjectionRow::Collapsed { lines, range } => {
                    assert_eq!(doc.line(lines.start).unwrap().range.start, range.start);
                    assert_eq!(doc.line(lines.end - 1).unwrap().range.end, range.end);
                    lines.clone()
                }
                ProjectionRow::Spacer { .. } => 0..0,
            })
            .collect();
        assert_eq!(lines, (1..=doc.line_count()).collect::<Vec<_>>());
    }
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
