use std::cell::Cell;

use codemirror_rs::{
    EditorState,
    merge::{MergePaneGeometry, MergeSpacer, MergeView, MergeViewConfig, Side},
};
use serde_json::Value;

fn position(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn spacers(value: &Value) -> Vec<MergeSpacer> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|row| MergeSpacer {
            position: position(&row[0]),
            height: row[1].as_f64().unwrap(),
            after: row[2].as_bool().unwrap(),
        })
        .collect()
}

fn view(a: &str, b: &str) -> MergeView {
    MergeView::new(
        EditorState::new(a),
        EditorState::new(b),
        MergeViewConfig::default(),
    )
    .unwrap()
}

#[test]
fn measured_alignment_matches_pinned_spacer_plans_and_queries() {
    for line in include_str!("fixtures/merge_alignment_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let view = view(row["a"].as_str().unwrap(), row["b"].as_str().unwrap());
        let old = [0, 1].map(|i| spacers(&row["old"][i]));
        let panes = [0, 1].map(|i| {
            let raw = &row["geometry"][i];
            MergePaneGeometry {
                document_top: raw["document_top"].as_f64().unwrap(),
                content_height: raw["content_height"].as_f64().unwrap(),
                viewport_start: position(&raw["viewport_start"]),
                spacers: &old[i],
            }
        });
        let mut queries = row["queries"].as_array().unwrap().iter();
        let plan = view
            .plan_alignment(panes, |side, at| {
                let next = queries.next().expect("one measurement per pinned query");
                assert_eq!(
                    side,
                    if position(&next[0]) == 0 {
                        Side::A
                    } else {
                        Side::B
                    }
                );
                assert_eq!(at, position(&next[1]));
                next[2].as_f64()
            })
            .unwrap_or_else(|| panic!("{line}"));
        assert_eq!(queries.len(), 0, "{line}");
        let expected = [0, 1].map(|i| spacers(&row["spacers"][i]));
        for (i, result) in plan.into_iter().enumerate() {
            if expected[i] == old[i] {
                assert!(result.is_none(), "{line}");
            } else {
                assert_eq!(result.unwrap(), expected[i], "{line}");
            }
        }
    }
}

#[test]
fn invalid_geometry_returns_no_partial_plan() {
    let view = view("😀", "😀");
    let pane = MergePaneGeometry {
        document_top: 0.0,
        content_height: 20.0,
        viewport_start: 0,
        spacers: &[],
    };
    let invalid = MergePaneGeometry {
        viewport_start: 2,
        ..pane
    };
    let called = Cell::new(false);
    assert!(
        view.plan_alignment([pane, invalid], |_, _| {
            called.set(true);
            Some(0.0)
        })
        .is_none()
    );
    assert!(!called.get());
    assert!(view.plan_alignment([pane, pane], |_, _| None).is_none());
    assert!(
        view.plan_alignment([pane, pane], |_, _| Some(f64::INFINITY))
            .is_none()
    );
}
