//! Side-by-side collapse resets from the verified @codemirror/merge 6.13.0 pin.
//! Replay with `tests/fixtures/merge_collapse_reconfigure.mjs`.

use std::sync::Arc;

use codemirror_merge::{
    CollapseConfig, MergeView, MergeViewConfig, ProjectionRow, Side, get_chunks,
};
use codemirror_state::{Change, ChangeSet, EditorSelection, EditorState, Transaction};
use serde_json::{Value, json};

const SIDES: [Side; 2] = [Side::A, Side::B];

fn collapse(value: &Value) -> Option<CollapseConfig> {
    (!value.is_null()).then(|| CollapseConfig {
        margin: number(&value["margin"]),
        min_size: number(&value["minSize"]),
    })
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn snapshot(pair: &MergeView, kept: bool) -> Value {
    let panes = SIDES.map(|side| {
        let state = pair.state(side);
        let hidden = pair.projection().collapsed_ranges(side);
        let rows: Vec<_> = pair
            .projection()
            .rows(side)
            .iter()
            .filter_map(|row| match row {
                ProjectionRow::Collapsed { range, .. } => Some(range.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(rows, hidden, "each range must replace one row group");
        json!({"doc": state.text().as_str(), "head": state.selection().main().head(),
            "hidden": hidden.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>()})
    });
    assert_eq!(
        pair.projection().rows(Side::A).len(),
        pair.projection().rows(Side::B).len()
    );
    json!({"panes": panes, "kept": kept})
}

#[test]
fn side_by_side_collapse_reset_matches_pinned_reconfiguration() {
    for row in include_str!("fixtures/merge_collapse_reconfigure.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let states = [0, 1].map(|i| {
            let pane = &row["initial"]["panes"][i];
            let mut state = EditorState::new(pane["doc"].as_str().unwrap());
            let head = number(&pane["head"]);
            state
                .update(Transaction::default().with_selection(EditorSelection::single(head, head)))
                .unwrap();
            state
        });
        let [a, b] = states;
        let mut pair = MergeView::new(
            a,
            b,
            MergeViewConfig {
                collapse_unchanged: collapse(&row["zero"]),
                ..MergeViewConfig::default()
            },
        )
        .unwrap();
        assert_eq!(
            snapshot(&pair, true),
            row["initial"],
            "{}: build",
            row["name"]
        );
        for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let before = get_chunks(pair.state(Side::A)).unwrap().unwrap().0;
            if let Some(c) = step.get("collapse") {
                let collapse = collapse(c);
                if pair.config().collapse_unchanged == collapse {
                    pair.reconfigure_collapse(collapse);
                } else {
                    pair.reconfigure(MergeViewConfig {
                        collapse_unchanged: collapse,
                        ..pair.config()
                    });
                }
            } else if let Some(side) = step["expand"].as_str() {
                let side = if side == "a" { Side::A } else { Side::B };
                let at = pair
                    .state(side)
                    .text()
                    .as_str()
                    .find(step["line"].as_str().unwrap())
                    .unwrap();
                assert!(pair.expand(side, at));
                // Unchanged collapse values in the general settings update keep expansions.
                pair.reconfigure(MergeViewConfig {
                    first: side,
                    ..pair.config()
                });
            } else {
                let needle = step["edit"].as_str().unwrap();
                let at = pair.state(Side::B).text().as_str().find(needle).unwrap();
                let changes = ChangeSet::single(Change::new(
                    at..at + needle.len(),
                    step["insert"].as_str().unwrap(),
                ))
                .unwrap();
                pair.dispatch(Side::B, Transaction::new(changes)).unwrap();
            }
            let a = get_chunks(pair.state(Side::A)).unwrap().unwrap().0;
            let b = get_chunks(pair.state(Side::B)).unwrap().unwrap().0;
            assert!(Arc::ptr_eq(&a, &b));
            assert_eq!(pair.chunks(), a.as_ref());
            assert_eq!(
                snapshot(&pair, Arc::ptr_eq(&before, &a)),
                step["expected"],
                "{}: step {}",
                row["name"],
                i + 1
            );
        }

        // The reset only changes presentation. Each revert direction still
        // reconstructs the peer exactly, including its original line endings.
        for destination in SIDES {
            let mut pair = pair.clone();
            let source = pair.state(destination.other()).text().clone();
            pair.reconfigure(MergeViewConfig {
                revert_to: Some(destination),
                ..pair.config()
            });
            assert_eq!(pair.chunks().len(), 2);
            assert!(pair.revert(1).unwrap());
            assert!(pair.revert(0).unwrap());
            assert!(pair.chunks().is_empty());
            assert_eq!(pair.state(destination).text(), &source);
            assert_eq!(pair.state(destination.other()).text(), &source);
        }
    }
}

#[test]
fn construction_does_not_hide_a_changed_unterminated_last_line() {
    for [a, b] in [["head\r\nold😀", "head\r\nnew😀"], ["", "new😀"]] {
        let pair = MergeView::new(
            EditorState::new(a),
            EditorState::new(b),
            MergeViewConfig {
                collapse_unchanged: Some(CollapseConfig {
                    margin: 0,
                    min_size: 1,
                }),
                ..MergeViewConfig::default()
            },
        )
        .unwrap();
        let rows = pair.projection().rows(Side::B);
        assert!(rows.contains(&ProjectionRow::Line {
            number: if a.is_empty() { 1 } else { 2 },
            range: (b.len() - "new😀".len())..b.len()
        }));
        assert!(
            pair.projection()
                .collapsed_ranges(Side::B)
                .iter()
                .all(|r| r.end < b.len())
        );
    }
}
