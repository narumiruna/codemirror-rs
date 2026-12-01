//! Replay covered collapse widgets from SHA-512-verified @codemirror/merge 6.13.0.

use codemirror_merge::{CollapseConfig, MergeView, MergeViewConfig, ProjectionRow, Side};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
use serde_json::{Value, json};

#[test]
fn covered_collapse_row_reappears_after_expansion_lf() {
    replay("LF");
}

#[test]
fn covered_collapse_row_reappears_after_expansion_crlf() {
    replay("CRLF");
}

fn replay(name: &str) {
    let row = include_str!("fixtures/merge_collapse_covered.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == name)
        .unwrap();
    let side = [Side::A, Side::B][byte(&row["edited"])];
    let [a, b] = [0, 1].map(|i| EditorState::new(row["raw"][i].as_str().unwrap()));
    let mut view = MergeView::new(
        a,
        b,
        MergeViewConfig {
            collapse_unchanged: Some(CollapseConfig {
                margin: 1,
                min_size: 1,
            }),
            ..MergeViewConfig::default()
        },
    )
    .unwrap();
    assert_eq!(snapshot(&view), row["initial"], "{name}: initial");

    let changes = &row["changes"];
    let range = byte(&changes[0])..byte(&changes[1]);
    let edit = ChangeSet::single(Change::new(range, changes[2].as_str().unwrap())).unwrap();
    view.dispatch(side, Transaction::new(edit)).unwrap();
    assert_eq!(view.state(side).text(), view.state(side.other()).text());
    assert!(view.chunks().is_empty());
    assert_eq!(snapshot(&view), row["mapped"], "{name}: mapped rows");

    for expansion in row["expansions"].as_array().unwrap() {
        let at = byte(&expansion["at"]);
        assert!(view.expand(side, at), "{name}: expand at {at}");
        assert_eq!(
            snapshot(&view),
            expansion["panes"],
            "{name}: expand at {at}"
        );
    }
}

fn snapshot(view: &MergeView) -> Value {
    let projection = view.projection();
    json!([Side::A, Side::B].map(|side| {
        let hidden: Vec<_> = projection
            .collapsed_ranges(side)
            .iter()
            .map(|range| [range.start, range.end])
            .collect();
        let rows: Vec<_> = projection
            .rows(side)
            .iter()
            .filter_map(|row| match row {
                ProjectionRow::Line { range, .. } => Some(("line", range.start)),
                ProjectionRow::Collapsed { range, .. } => Some(("collapsed", range.start)),
                ProjectionRow::Spacer { .. } => None,
            })
            .collect();
        json!({"hidden": hidden, "rows": rows})
    }))
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
