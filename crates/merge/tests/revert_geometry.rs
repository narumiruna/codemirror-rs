//! Replay the SHA-512-verified @codemirror/merge 6.13.0 revert controls.

use codemirror_merge::{MergeView, MergeViewConfig, Side};
use codemirror_state::{
    Assoc, Change, ChangeSet, EditorState, MapMode, Text, Transaction, transaction_filter,
};
use serde_json::{Value, json};

#[test]
fn measured_controls_match_the_pinned_viewports_and_line_tops() {
    for line in include_str!("fixtures/merge_revert_geometry.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let raw = [0, 1].map(|i| row["raw"][i].as_str().unwrap());
        let mut view = make_view(raw);
        let first = if row["orientation"] == "a-b" {
            Side::A
        } else {
            Side::B
        };
        let revert_to = match row["destination"].as_str() {
            Some("a-to-b") => Some(Side::B),
            Some("b-to-a") => Some(Side::A),
            None => None,
            _ => unreachable!(),
        };
        view.reconfigure(MergeViewConfig {
            first,
            revert_to,
            ..view.config()
        });
        let viewports =
            [0, 1].map(|i| byte(&row["viewports"][i][0])..byte(&row["viewports"][i][1]));
        let mut queries = Vec::new();
        let controls = view
            .plan_revert_controls(viewports, |at| {
                let line = view.state(Side::A).text().line_at(at)?;
                let top = line.number as f64 * 20.0 + 0.5;
                queries.push(json!([at, top]));
                Some(top)
            })
            .unwrap_or_else(|| panic!("no plan: {name}"));
        let buttons: Vec<_> = controls
            .iter()
            .map(|measured| {
                let control = measured.control;
                assert_eq!(Some(control.destination), revert_to, "{name}");
                json!([
                    control.chunk,
                    control.positions[0],
                    control.positions[1],
                    measured.top,
                    if measured.points_left { "⇜" } else { "⇝" },
                ])
            })
            .collect();
        assert_eq!(json!(buttons), row["buttons"], "{name}: controls");
        assert_eq!(json!(queries), row["queries"], "{name}: measurements");
        assert_eq!(docs(&view), json!(raw), "{name}: planning preserves text");

        if !row["activate"].is_null() {
            let index = byte(&row["activate"]);
            let destination = controls
                .iter()
                .find(|measured| measured.control.chunk == index)
                .unwrap()
                .control
                .destination;
            let source = destination.other();
            let original_chunks = view.chunks().to_vec();
            let chunk = &original_chunks[index];
            let insert = view
                .state(source)
                .text()
                .slice(chunk.range(source))
                .unwrap();
            let inverse = ChangeSet::single(Change::new(chunk.range(destination), insert))
                .unwrap()
                .inverted(view.state(destination).text())
                .unwrap();
            assert!(view.revert(index).unwrap());
            assert_eq!(docs(&view), row["applied"], "{name}: bytes after revert");
            view.dispatch(destination, Transaction::new(inverse))
                .unwrap();
            assert_eq!(docs(&view), json!(raw), "{name}: inverse restores bytes");
            assert_eq!(
                view.chunks(),
                original_chunks,
                "{name}: inverse restores chunks"
            );
            assert!(view.revert(index).unwrap());
            assert_eq!(docs(&view), row["applied"], "{name}: replay after inverse");
        }
    }
}

#[test]
fn invalid_viewports_and_measurements_do_not_return_a_partial_plan() {
    let view = make_view(["😀\r\nold", "😀\r\nnew"]);
    for (start, end) in [(1, 9), (5, 9), (0, 10), (9, 6)] {
        assert!(
            view.plan_revert_controls([0..9, start..end], |_| unreachable!())
                .is_none()
        );
    }
    for top in [None, Some(f64::INFINITY), Some(f64::NAN)] {
        assert!(view.plan_revert_controls([0..9, 0..9], |_| top).is_none());
    }
}

#[test]
fn revert_proposals_are_scoped_before_destination_filters() {
    let a = "aé\nlast";
    let b = "a猫\nextra\nlast";
    for destination in [Side::A, Side::B] {
        let pane = |source| {
            EditorState::create_from_text(
                Text::new(source),
                None,
                transaction_filter(|state, tx| {
                    if tx.is_user_event("revert") {
                        let len = state.text().len();
                        assert!(
                            tx.changes()
                                .map_pos_mode(len, Assoc::After, MapMode::Simple)
                                .is_some()
                        );
                        assert_eq!(
                            tx.changes()
                                .map_pos_mode(len + 1, Assoc::After, MapMode::Simple),
                            None
                        );
                    }
                    Ok(tx)
                }),
            )
            .unwrap()
        };
        let mut view = MergeView::new(
            pane(a),
            pane(b),
            MergeViewConfig {
                revert_to: Some(destination),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(view.revert(0).unwrap());
        assert!(view.chunks().is_empty());
        let source = if destination == Side::A { b } else { a };
        assert_eq!(docs(&view), json!([source, source]));
    }
}

fn make_view([a, b]: [&str; 2]) -> MergeView {
    MergeView::new(
        EditorState::new(a),
        EditorState::new(b),
        MergeViewConfig {
            revert_to: Some(Side::B),
            ..MergeViewConfig::default()
        },
    )
    .unwrap()
}

fn docs(view: &MergeView) -> Value {
    json!([Side::A, Side::B].map(|side| view.state(side).text().as_str()))
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
