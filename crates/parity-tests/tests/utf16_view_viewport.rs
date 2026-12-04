use std::ops::Range;

use codemirror_rs::{
    EditError,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Text, TransactionChanges, TransactionSpec,
        view::{EditorView, ViewMeasurements, ViewUpdate, Viewport},
    },
};
use serde_json::{Value, json};

fn text(lines: Vec<Vec<u16>>) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(text: Text) -> EditorState {
    EditorState::new(text, EditorSelection::single(0, 0)).unwrap()
}

fn range(value: &Value) -> Range<usize> {
    let [from, to] = serde_json::from_value::<[usize; 2]>(value.clone()).unwrap();
    from..to
}

fn viewport(text: &Text, interval: &Value, visible: &Value) -> Viewport {
    Viewport::new(
        text,
        range(interval),
        visible.as_array().unwrap().iter().map(range),
    )
    .unwrap()
}

fn apply(view: &mut EditorView, changes: &ChangeSet) -> ViewUpdate {
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(changes)),
        ..TransactionSpec::default()
    }])
    .unwrap()
}

#[test]
fn pinned_visibility_flags_distinguish_unit_mapping_from_movement() {
    let mut lines = include_str!("fixtures/utf16_view_viewport.jsonl").lines();
    let initial: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let initial_text = text(serde_json::from_value(initial["initial"].clone()).unwrap());
    let mut view = EditorView::new(state(initial_text));
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let previous = view.viewport().clone();
        let report = if let Some(wire) = row["changes"].as_str() {
            apply(&mut view, &ChangeSet::from_json(wire).unwrap())
        } else {
            view.set_viewport(viewport(
                view.state().text(),
                &row["interval"],
                &row["visible"],
            ))
            .unwrap()
            .unwrap()
        };
        assert_eq!(&previous, report.start_viewport(), "{name}");
        assert_eq!(report.viewport(), view.viewport(), "{name}");
        assert_eq!(
            json!(view.state().text().to_lines()),
            row["lines"],
            "{name}"
        );
        assert_eq!(
            view.viewport(),
            &viewport(view.state().text(), &row["interval"], &row["visible"]),
            "{name}"
        );
        assert_eq!(
            json!([
                report.viewport_changed(),
                report.viewport_moved(),
                report.geometry_changed()
            ]),
            row["flags"],
            "{name}"
        );
        assert!(!report.focus_changed());
    }
}

fn sample(row: &Value, block: bool) -> ViewMeasurements {
    let pair = |name| serde_json::from_value::<[f64; 2]>(row[name].clone()).unwrap();
    ViewMeasurements {
        scroller_size: pair("scroller"),
        content_width: row["contentWidth"].as_f64().unwrap(),
        scale: pair("scale"),
        vertical_padding: pair("padding"),
        block_heights_changed: block,
        text_metrics_changed: false,
    }
}

#[test]
fn measurements_use_the_same_flags_as_the_pinned_byte_view() {
    let mut lines = include_str!("fixtures/view_geometry_flags.jsonl").lines();
    let first: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let input = first["doc"]
        .as_str()
        .unwrap()
        .split('\n')
        .map(|line| line.encode_utf16().collect())
        .collect();
    let mut view = EditorView::new(state(text(input)));
    let full = view.viewport().clone();
    let first = view
        .set_measured_layout(full.clone(), sample(&first["initial"], false))
        .unwrap()
        .unwrap();
    assert!(first.geometry_changed());
    assert!(!first.height_changed());
    assert!(!first.viewport_changed());
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        let actual = if row["kind"] == "edit" {
            let changes = ChangeSet::of(
                view.state().text().len(),
                [Change::new(0..1, text(vec![vec![108]]))],
            )
            .unwrap();
            Some(apply(&mut view, &changes))
        } else {
            let viewport = viewport(view.state().text(), &row["viewport"], &row["ranges"]);
            view.set_measured_layout(viewport, sample(&row["metrics"], row["block"] == true))
                .unwrap()
        };
        let flags: Vec<_> = actual.iter().map(|update| json!({
            "geometry": update.geometry_changed(), "height": update.height_changed(),
            "viewport": update.viewport_changed(), "focus": update.focus_changed(), "doc": update.doc_changed()
        })).collect();
        assert_eq!(json!(flags), row["updates"], "{}", row["name"]);
    }
}

#[test]
fn invalid_geometry_does_not_replace_the_viewport_or_effective_scale() {
    let input = text(vec![vec![0xd800, 0xdc00, 0xd801]]);
    let initial = state(input);
    let mut view = EditorView::new(initial.clone());
    let current = Viewport::new(initial.text(), 1..3, [1..2, 2..3]).unwrap();
    assert_eq!(current.visible_ranges(), std::slice::from_ref(&(1..3)));
    for invalid in [0..2, 4..4] {
        assert!(matches!(
            Viewport::new(initial.text(), 1..3, std::iter::once(invalid)),
            Err(EditError::InvalidRange)
        ));
    }
    let measured = |scale| ViewMeasurements {
        scroller_size: [100.0, 60.0],
        content_width: 100.0,
        scale,
        vertical_padding: [2.0, 3.0],
        block_heights_changed: false,
        text_metrics_changed: false,
    };
    view.set_measured_layout(current.clone(), measured([1.0, 1.0]))
        .unwrap()
        .unwrap();
    let larger = Viewport::complete(&text(vec![vec![0; 9]]));
    assert!(matches!(
        view.set_measured_layout(larger, measured([1.2, 1.2])),
        Err(EditError::InvalidRange)
    ));
    assert!(matches!(
        view.set_measured_layout(current.clone(), measured([f64::NAN, 2.0])),
        Err(EditError::InvalidRange)
    ));
    assert!(view.state().same_snapshot(&initial));
    assert_eq!(view.viewport(), &current);
    assert!(
        view.set_measured_layout(current.clone(), measured([1.003, 1.0]))
            .unwrap()
            .is_none()
    );
    assert!(
        view.set_measured_layout(current, measured([1.006, 1.0]))
            .unwrap()
            .unwrap()
            .geometry_changed()
    );
}
