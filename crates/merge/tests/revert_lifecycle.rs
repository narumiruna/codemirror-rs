//! Replay Chrome control identity from SHA-512-verified @codemirror/merge 6.13.0.

use codemirror_merge::{MergeRevertControlState, MergeView, MergeViewConfig, Side};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
use serde_json::{Value, json};

#[test]
fn visible_revert_controls_reuse_current_chunk_indices() {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/merge_revert_lifecycle.jsonl")).unwrap();
    let pad = row["pad"].as_str().unwrap().repeat(byte(&row["repeat"]));
    let separator = row["separator"].as_str().unwrap();
    let [a, b] = [0, 1].map(|i| {
        row["template"][i]
            .as_str()
            .unwrap()
            .replace("{pad}", &pad)
            .replace('\n', separator)
    });
    let mut view = make_view(&a, &b);
    let mut controls = MergeRevertControlState::default();
    let mut previous = Vec::new();
    for step in row["steps"].as_array().unwrap() {
        let name = step["name"].as_str().unwrap();
        let edit = &step["edit"];
        if !edit.is_null() {
            let range = byte(&edit[0])..byte(&edit[1]);
            let changes = ChangeSet::single(Change::new(range, edit[2].as_str().unwrap())).unwrap();
            view.dispatch(Side::A, Transaction::new(changes)).unwrap();
        }
        for config in step["config"].as_array().unwrap() {
            let mut next = view.config();
            if let Some(order) = config.get("orientation") {
                next.first = match order.as_str() {
                    Some("a-b") => Side::A,
                    Some("b-a") => Side::B,
                    _ => unreachable!(),
                };
            }
            if let Some(destination) = config.get("revertControls") {
                next.revert_to = match destination.as_str() {
                    Some("b-to-a") => Some(Side::A),
                    Some("a-to-b") => Some(Side::B),
                    None => None,
                    _ => unreachable!(),
                };
            }
            view.reconfigure(next);
        }
        let retained: Vec<_> = view
            .chunks()
            .iter()
            .map(|chunk| {
                ordinal(
                    previous
                        .iter()
                        .position(|old| chunk.shares_changes_with(old)),
                )
            })
            .collect();
        assert_eq!(json!(retained), step["retained"], "{name}: chunk identity");
        previous = view.chunks().to_vec();

        let viewports =
            [0, 1].map(|i| byte(&step["viewports"][i][0])..byte(&step["viewports"][i][1]));
        let plan = controls
            .update(&view, viewports, |at| {
                let line = view.state(Side::A).text().line_at(at)?;
                Some(line.number as f64 * 20.0 + 0.5)
            })
            .unwrap();
        let buttons: Vec<_> = plan
            .iter()
            .map(|update| {
                let measured = update.measured;
                let control = measured.control;
                json!([
                    control.chunk,
                    ordinal(update.previous),
                    control.positions[0],
                    control.positions[1],
                    measured.top,
                    if measured.points_left { "⇜" } else { "⇝" },
                ])
            })
            .collect();
        assert_eq!(
            json!(buttons),
            step["buttons"],
            "{name}: button reuse and placement"
        );
    }
}

#[test]
fn failed_measurement_preserves_the_last_successful_refresh() {
    let view = make_view("x\r\nshared 😀\r\na", "y\r\nshared 😀\r\nb");
    let mut controls = MergeRevertControlState::default();
    let full = [Side::A, Side::B].map(|side| 0..view.state(side).text().len());
    let initial = controls.update(&view, full.clone(), |_| Some(0.0)).unwrap();
    assert_eq!(initial.len(), 2);
    assert!(initial.iter().all(|control| control.previous.is_none()));

    let mut invalid = full.clone();
    invalid[0].start = 2; // Inside CRLF.
    assert!(
        controls
            .update(&view, invalid, |_| unreachable!())
            .is_none()
    );
    assert!(
        controls
            .update(&view, full.clone(), |at| (at == 0).then_some(0.0))
            .is_none()
    );

    let next = controls.update(&view, full, |_| Some(1.0)).unwrap();
    assert_eq!(
        next.iter()
            .map(|control| control.previous)
            .collect::<Vec<_>>(),
        [Some(0), Some(1)]
    );
    assert!(next.iter().all(|control| control.measured.top == 1.0));
}

fn make_view(a: &str, b: &str) -> MergeView {
    MergeView::new(
        EditorState::new(a),
        EditorState::new(b),
        MergeViewConfig {
            revert_to: Some(Side::B),
            ..Default::default()
        },
    )
    .unwrap()
}

fn ordinal(index: Option<usize>) -> isize {
    index.map_or(-1, |i| isize::try_from(i).unwrap())
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
