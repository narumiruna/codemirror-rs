//! Replay transaction-by-transaction collapse mapping in @codemirror/merge 6.13.0.

use codemirror_merge::{CollapseConfig, MergeView, MergeViewConfig, ProjectionRow, Side};
use codemirror_state::{Change, ChangeSet, EditError, EditorState, Transaction};
use serde_json::{Value, json};

#[test]
fn collapse_maps_each_accepted_edit_before_pruning_changed_chunks() {
    for row in cases() {
        let name = row["name"].as_str().unwrap();
        let (mut view, edited, transactions) = prepare(&row);
        assert_eq!(snapshot(&view), row["initial"], "{name}: initial");
        view.dispatch_batch(edited, transactions).unwrap();
        assert_eq!(
            view.chunks().len(),
            number(&row["chunks"]),
            "{name}: final chunks"
        );
        assert_eq!(snapshot(&view), row["final"], "{name}: final");
    }
}

#[test]
fn invalid_later_transaction_does_not_publish_mapped_collapse() {
    let row = cases().next().unwrap();
    let (mut view, edited, mut transactions) = prepare(&row);
    transactions[1] = Transaction::new(ChangeSet::single(Change::new(0..100, "")).unwrap());
    let chunks = view.chunks().to_vec();
    assert_eq!(
        view.dispatch_batch(edited, transactions),
        Err(EditError::InvalidRange)
    );
    assert_eq!(snapshot(&view), row["initial"]);
    assert_eq!(view.chunks(), chunks);
}

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/merge_collapse_batch.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn prepare(row: &Value) -> (MergeView, Side, Vec<Transaction>) {
    let [a, b] = [0, 1].map(|i| EditorState::new(row["initial"][i]["doc"].as_str().unwrap()));
    let view = MergeView::new(
        a,
        b,
        MergeViewConfig {
            collapse_unchanged: Some(CollapseConfig {
                margin: number(&row["collapse"]["margin"]),
                min_size: number(&row["collapse"]["minSize"]),
            }),
            ..MergeViewConfig::default()
        },
    )
    .unwrap();
    let edited = if row["edited"] == "a" {
        Side::A
    } else {
        Side::B
    };
    let transactions = row["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|edits| {
            let edits = edits.as_array().unwrap().iter().map(|edit| {
                Change::new(
                    number(&edit[0])..number(&edit[1]),
                    edit[2].as_str().unwrap(),
                )
            });
            Transaction::new(ChangeSet::new(edits.collect()).unwrap())
        })
        .collect();
    (view, edited, transactions)
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn snapshot(view: &MergeView) -> Value {
    let panes = [Side::A, Side::B].map(|side| {
        let ranges = view.projection().collapsed_ranges(side);
        let rows: Vec<_> = view
            .projection()
            .rows(side)
            .iter()
            .filter_map(|row| match row {
                ProjectionRow::Collapsed { range, .. } => Some(range.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(rows, ranges);
        let hidden: Vec<_> = ranges
            .iter()
            .map(|range| [range.start, range.end])
            .collect();
        json!({"doc": view.state(side).text().as_str(), "hidden": hidden})
    });
    assert_eq!(
        view.projection().rows(Side::A).len(),
        view.projection().rows(Side::B).len()
    );
    json!(panes)
}
