use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Change, ChangeSet, EditError, EditorState, Text, Transaction,
    view::{EditorView, ViewMeasurements, ViewUpdate, Viewport, update_listener},
};
use serde_json::{Value, json};

type Log = Arc<Mutex<Vec<Value>>>;

fn flags(update: &ViewUpdate<'_>) -> Value {
    json!({"geometry": update.geometry_changed(), "height": update.height_changed,
        "viewport": update.viewport_changed, "focus": update.focus_changed, "doc":update.doc_changed()})
}

fn observed_state(doc: &str) -> (EditorState, Log) {
    let log = Log::default();
    let seen = log.clone();
    let state = EditorState::with_extensions(
        doc,
        update_listener(move |update| {
            if !update.doc_changed() {
                assert!(update.transactions.is_empty());
            }
            seen.lock().unwrap().push(flags(update));
            Ok(())
        }),
    )
    .unwrap();
    (state, log)
}

fn measurement(row: &Value, block: bool) -> ViewMeasurements {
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

fn viewport(text: &Text, row: &Value) -> Viewport {
    let [from, to] = serde_json::from_value::<[usize; 2]>(row["viewport"].clone()).unwrap();
    let ranges = row["ranges"].as_array().unwrap().iter().map(|range| {
        let [a, b] = serde_json::from_value::<[usize; 2]>(range.clone()).unwrap();
        a..b
    });
    Viewport::new(text, from..to, ranges).unwrap()
}

#[test]
fn geometry_and_height_flags_follow_pinned_chromium_measurements() {
    let mut lines = include_str!("fixtures/view_geometry_flags.jsonl").lines();
    let first: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let (state, log) = observed_state(first["doc"].as_str().unwrap());
    let mut view = EditorView::<()>::new(state);
    view.set_measured_layout(
        viewport(view.state().text(), &first),
        false,
        measurement(&first["initial"], false),
    )
    .unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        [json!({"geometry":true,"height":false,"viewport":false,"focus":false,"doc":false})]
    );
    log.lock().unwrap().clear();
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["kind"] == "edit" {
            let changes = ChangeSet::single(Change::new(0..1, "l")).unwrap();
            view.update(Transaction::new(changes), (), |_| (None, ()))
                .unwrap();
        } else {
            view.set_measured_layout(
                viewport(view.state().text(), &row),
                false,
                measurement(&row["metrics"], row["block"] == true),
            )
            .unwrap();
        }
        assert_eq!(
            json!(std::mem::take(&mut *log.lock().unwrap())),
            row["updates"],
            "{}",
            row["name"]
        );
    }
    assert_eq!(view.state().text().as_str(), "lirst\nsecond\nthird");
}

#[test]
fn scale_drift_uses_the_last_effective_sample_and_invalid_reports_are_atomic() {
    let (state, log) = observed_state("a😀b");
    let mut view = EditorView::<()>::new(state);
    let current = Viewport::complete(view.state().text());
    let sample = |scale| ViewMeasurements {
        scroller_size: [190.0, 80.0],
        content_width: 190.0,
        scale,
        vertical_padding: [4.0, 4.0],
        block_heights_changed: false,
        text_metrics_changed: false,
    };
    view.set_measured_layout(current.clone(), false, sample([1.0, 1.0]))
        .unwrap();
    log.lock().unwrap().clear();
    let invalid = sample([f64::NAN, 1.0]);
    assert_eq!(
        view.set_measured_layout(current.clone(), true, invalid),
        Err(EditError::InvalidRange)
    );
    let foreign = Text::new("abcabc");
    let foreign_viewport = Viewport::around(&foreign, std::iter::once(2..6)).unwrap();
    assert_eq!(
        view.set_measured_layout(foreign_viewport, true, sample([1.5, 1.5])),
        Err(EditError::InvalidRange)
    );
    assert!(!view.focused());
    assert_eq!(*view.viewport(), current);
    view.set_measured_layout(current.clone(), false, sample([1.003, 1.0]))
        .unwrap();
    assert!(log.lock().unwrap().is_empty());
    view.set_measured_layout(current.clone(), false, sample([1.006, 1.003]))
        .unwrap();
    assert_eq!(log.lock().unwrap().len(), 1);
    view.set_measured_layout(current.clone(), false, sample([1.006, 1.006]))
        .unwrap();
    assert_eq!(log.lock().unwrap().len(), 1);
    let mut refreshed = sample([1.006, 1.006]);
    refreshed.text_metrics_changed = true;
    view.set_measured_layout(current, false, refreshed).unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        [
            json!({"geometry":true,"height":false,"viewport":false,"focus":false,"doc":false}),
            json!({"geometry":true,"height":false,"viewport":false,"focus":false,"doc":false}),
        ]
    );
}
