//! Replay collapsed ranges that map to the same start in @codemirror/merge 6.13.0.

use codemirror_merge::{CollapseConfig, MergeView, MergeViewConfig, ProjectionRow, Side};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
use serde_json::{Value, json};

#[test]
fn identical_mapped_ranges_use_one_projection_row() {
    for row in cases() {
        let name = row["edited"].as_str().unwrap();
        let (view, _) = replace_pane(&row);
        assert_eq!(
            hidden(&view),
            panes(&row["mapped"], "hidden"),
            "{name}: mapped ranges"
        );
        assert_eq!(
            widgets(&view),
            counts(&row["mapped"]),
            "{name}: mapped rows"
        );
    }
}

#[test]
fn expanding_a_shared_start_clears_every_matching_range() {
    for row in cases() {
        let name = row["edited"].as_str().unwrap();
        let (mut view, edited) = replace_pane(&row);
        assert!(view.expand(edited, 0), "{name}: expand existing row");
        assert_eq!(
            hidden(&view),
            panes(&row["expanded"], "hidden"),
            "{name}: expanded ranges"
        );
        assert_eq!(
            widgets(&view),
            counts(&row["expanded"]),
            "{name}: expanded rows"
        );
        assert!(!view.expand(edited, 0), "{name}: no matching range left");
        assert_eq!(view.state(Side::A).text(), view.state(Side::B).text());
        assert!(view.chunks().is_empty());
    }
}

#[test]
fn touching_one_shared_start_range_removes_all_matching_ranges() {
    for line in include_str!("fixtures/merge_collapse_prune_shared_start.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let edited = row["edited"].as_str().unwrap();
        let name = format!("edited {edited}, touch {}", row["touch"]);
        let mut view = make_view(&row);
        assert_eq!(hidden(&view), panes(&row["initial"], "hidden"), "{name}");
        let changes = row["edits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|edit| {
                let [from, to] =
                    [0, 1].map(|i| usize::try_from(edit[i].as_u64().unwrap()).unwrap());
                Change::new(from..to, edit[2].as_str().unwrap())
            })
            .collect();
        let side = if edited == "a" { Side::A } else { Side::B };
        view.dispatch(side, Transaction::new(ChangeSet::new(changes).unwrap()))
            .unwrap();
        assert_eq!(
            json!([Side::A, Side::B].map(|side| view.state(side).text().as_str())),
            row["docs"],
            "{name}: edited bytes"
        );
        assert_eq!(
            json!(
                view.chunks()
                    .iter()
                    .map(|chunk| {
                        let (a, b) = (chunk.range(Side::A), chunk.range(Side::B));
                        [a.start, a.end, b.start, b.end]
                    })
                    .collect::<Vec<_>>()
            ),
            row["chunks"],
            "{name}: chunks"
        );
        assert_eq!(hidden(&view), panes(&row["after"], "hidden"), "{name}");
        assert_eq!(widgets(&view), counts(&row["after"]), "{name}");
    }
}

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/merge_collapse_shared_start.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn replace_pane(row: &Value) -> (MergeView, Side) {
    let edited = if row["edited"] == "a" {
        Side::A
    } else {
        Side::B
    };
    let mut view = make_view(row);
    assert_eq!(hidden(&view), panes(&row["initial"], "hidden"));
    assert_eq!(widgets(&view), counts(&row["initial"]));
    let replace = Change::new(
        0..view.state(edited).text().len(),
        view.state(edited.other()).text().as_str(),
    );
    view.dispatch(
        edited,
        Transaction::new(ChangeSet::single(replace).unwrap()),
    )
    .unwrap();
    assert!(view.chunks().is_empty());
    (view, edited)
}

fn make_view(row: &Value) -> MergeView {
    let [a, b] = [0, 1].map(|i| EditorState::new(row["raw"][i].as_str().unwrap()));
    MergeView::new(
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
    .unwrap()
}

fn hidden(view: &MergeView) -> [Value; 2] {
    [Side::A, Side::B].map(|side| {
        let ranges: Vec<_> = view
            .projection()
            .collapsed_ranges(side)
            .iter()
            .map(|range| [range.start, range.end])
            .collect();
        json!(ranges)
    })
}

fn widgets(view: &MergeView) -> [Value; 2] {
    [Side::A, Side::B].map(|side| {
        json!(
            view.projection()
                .rows(side)
                .iter()
                .filter(|row| matches!(row, ProjectionRow::Collapsed { .. }))
                .count()
        )
    })
}

fn counts(snapshot: &Value) -> [Value; 2] {
    panes(snapshot, "widgets")
}

fn panes(snapshot: &Value, key: &str) -> [Value; 2] {
    [0, 1].map(|i| snapshot[i][key].clone())
}
