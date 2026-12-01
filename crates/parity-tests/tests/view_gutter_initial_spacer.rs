//! Compare initial-only gutter spacer lifetimes with the pinned browser trace.

use std::{
    ops::RangeInclusive,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use codemirror_rs::{
    EditorState, Extension, Transaction,
    view::{
        EditorView,
        gutters::{
            GutterConfig, GutterMarker, GutterSide, gutter, gutter_slots, gutter_with_identity,
            gutter_with_widget_marker,
        },
    },
};
use serde_json::{Value, json};

fn configure(view: &mut EditorView<()>, extensions: impl IntoIterator<Item = Extension>) {
    let effect = Extension::group(extensions).reconfigure();
    view.update(Transaction::default().with_effects([effect]), (), |_| {
        (None, ())
    })
    .unwrap();
}

fn insert(view: &mut EditorView<()>, at: usize, text: &str) {
    let changes = view.state().changes([(at..at, text)]).unwrap();
    view.update(Transaction::new(changes), (), |_| (None, ()))
        .unwrap();
}

#[test]
fn initial_only_spacers_are_sampled_once_per_view_slot_installation() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let config = |name: &'static str, side| {
        let calls = Arc::clone(&calls);
        GutterConfig {
            side,
            spacer: Some(Arc::new(move |state| {
                let text = format!("{name}:{}", state.text());
                calls.lock().unwrap().push(text.clone());
                GutterMarker::text(text)
            })),
            ..GutterConfig::default()
        }
    };
    let plain = gutter(config("plain", GutterSide::Before));
    let widget =
        gutter_with_widget_marker(config("widget", GutterSide::After), Arc::new(|_, _| None));
    let new = gutter(config("new", GutterSide::Before));
    let state =
        EditorState::with_extensions("a", Extension::group([plain.clone(), widget.clone()]))
            .unwrap();
    let mut view = EditorView::new(state.clone());
    let sample_only = RangeInclusive::new(2, 1);
    let mut expected = include_str!("fixtures/view_gutter_initial_spacer.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let mut record = |step, view: &EditorView<()>| {
        let observed_calls = std::mem::take(&mut *calls.lock().unwrap());
        let slots: Vec<_> = view
            .gutter_slots(sample_only.clone())
            .unwrap()
            .into_iter()
            .map(|slot| slot.spacer.unwrap().content.unwrap())
            .collect();
        assert_eq!(
            json!({"step": step, "calls": observed_calls, "slots": slots}),
            expected.next().unwrap(),
            "{step}"
        );
        assert!(calls.lock().unwrap().is_empty(), "resampled during {step}");
    };

    record("initial", &view);
    record("read again", &view);
    insert(&mut view, 1, "b");
    record("edit", &view);
    configure(&mut view, [widget.clone(), new, plain.clone()]);
    record("retain and add", &view);
    configure(&mut view, [widget.clone()]);
    record("remove", &view);
    configure(&mut view, [plain.clone(), widget.clone()]);
    record("reinstall", &view);
    configure(&mut view, []);
    record("remove all", &view);
    configure(&mut view, [plain, widget]);
    record("reinstall all", &view);
    view.set_state(state.clone());
    record("replace state", &view);
    let second = EditorView::new(state);
    record("second view", &second);
    insert(&mut view, 0, "!");
    record("first view edit", &view);
    record("second view unchanged", &second);
    assert!(expected.next().is_none());

    let snapshot = gutter_slots(view.state(), sample_only).unwrap();
    assert_eq!(snapshot[0].spacer, Some(GutterMarker::text("plain:!a")));
    assert_eq!(*calls.lock().unwrap(), ["plain:!a", "widget:!a"]);
}

#[test]
fn distinct_slots_with_the_same_config_keep_separate_spacers() {
    let count = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&count);
    let config = Arc::new(GutterConfig {
        spacer: Some(Arc::new(move |_| {
            GutterMarker::text(counter.fetch_add(1, Ordering::Relaxed).to_string())
        })),
        ..GutterConfig::default()
    });
    let first = gutter_with_identity(Arc::clone(&config));
    let second = gutter_with_identity(config);
    let state = EditorState::with_extensions(
        "",
        Extension::group([first.clone(), second.clone(), first.clone()]),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let samples = |view: &EditorView<()>| {
        view.gutter_slots(1..=1)
            .unwrap()
            .into_iter()
            .map(|slot| slot.spacer.unwrap().content.unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(count.load(Ordering::Relaxed), 2);
    assert_eq!(samples(&view), ["0", "1"]);
    configure(&mut view, [second, first]);
    assert_eq!(samples(&view), ["1", "0"]);
    assert_eq!(count.load(Ordering::Relaxed), 2);
}
