//! Line number spacer updates from the SHA-512-pinned view 6.44.0 browser replay.

use std::{
    ops::RangeInclusive,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    EditError, EditorSelection, EditorState, Extension, Transaction,
    line_projection::editor_line_extension,
    view::{
        EditorView,
        gutters::{LineNumberConfig, gutter_slots, line_numbers},
    },
};
use serde_json::{Value, json};

fn dispatch(view: &mut EditorView<()>, transaction: Transaction) {
    view.update(transaction, (), |_| (None, ())).unwrap();
}

fn select(view: &mut EditorView<()>, head: usize) {
    dispatch(
        view,
        Transaction::default().with_selection(EditorSelection::single(head, head)),
    );
}

fn reconfigure(view: &mut EditorView<()>, extension: Extension) {
    dispatch(
        view,
        Transaction::default().with_effects([extension.reconfigure()]),
    );
}

#[test]
fn line_number_formatter_samples_the_spacer_on_view_updates_not_reads() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let numbers = |tag: &'static str| {
        let calls = calls.clone();
        line_numbers(LineNumberConfig {
            format_number: Some(Arc::new(move |number, state| {
                let head = state.selection().main().head();
                if number > state.text().line_count() {
                    calls.lock().unwrap().push(json!([tag, number, head]));
                }
                format!("{tag}:{number}:{head}")
            })),
        })
    };
    let first = numbers("a");
    let replacement = numbers("b");
    let state = EditorState::with_extensions("first\nsecond", first.clone()).unwrap();
    let mut view = EditorView::new(state.clone());
    let sample_only = RangeInclusive::new(2, 1);
    let mut expected = include_str!("fixtures/view_line_number_spacer.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let mut record = |step: &str, view: &EditorView<()>| {
        let observed_calls = std::mem::take(&mut *calls.lock().unwrap());
        let slots = view.gutter_slots(sample_only.clone()).unwrap();
        let spacer = slots
            .first()
            .and_then(|slot| slot.spacer.as_ref())
            .and_then(|marker| marker.content.as_deref());
        assert_eq!(
            json!({"step": step, "calls": observed_calls, "spacer": spacer}),
            expected.next().unwrap(),
            "{step}"
        );
        assert!(calls.lock().unwrap().is_empty(), "read during {step}");
    };

    record("initial", &view);
    record("read again", &view);
    select(&mut view, 3);
    record("selection", &view);
    let end = view.state().text().len();
    let extension = "\nx".repeat(8);
    let changes = view
        .state()
        .changes([(end..end, extension.as_str())])
        .unwrap();
    dispatch(&mut view, Transaction::new(changes));
    record("ten lines", &view);
    dispatch(&mut view, Transaction::default());
    record("empty transaction", &view);
    reconfigure(&mut view, replacement);
    record("replace formatter", &view);
    reconfigure(&mut view, Extension::group([]));
    record("remove", &view);
    reconfigure(&mut view, first);
    record("reinstall", &view);
    view.set_state(state.clone());
    record("replace state", &view);
    let second = EditorView::new(state);
    record("second view", &second);
    select(&mut view, 2);
    record("first view changed", &view);
    record("second view unchanged", &second);
    assert!(expected.next().is_none());

    // A rejected update does not run the spacer formatter. Numbered rows
    // still format on projection, and state-only projection samples afresh.
    let rejected = view.update_checked(
        Transaction::default().with_selection(EditorSelection::single(1, 1)),
        (),
        |_| Err(EditError::InvalidRange),
        |_| unreachable!(),
    );
    assert!(matches!(rejected, Err(EditError::InvalidRange)));
    let scoped = view.gutter_slots(1..=1).unwrap();
    assert_eq!(
        scoped[0].rows[0].markers[0].content.as_deref(),
        Some("a:1:2")
    );
    assert_eq!(
        scoped[0].spacer.as_ref().unwrap().content.as_deref(),
        Some("a:9:2")
    );
    assert!(calls.lock().unwrap().is_empty());
    gutter_slots(view.state(), sample_only).unwrap();
    assert_eq!(*calls.lock().unwrap(), vec![json!(["a", 9, 2])]);
}

#[test]
fn spacer_uses_the_configured_logical_line_count() {
    let state = EditorState::with_extensions(
        "x\r".repeat(9),
        Extension::group([
            editor_line_extension(),
            line_numbers(LineNumberConfig {
                format_number: Some(Arc::new(|number, _| format!("line {number}"))),
            }),
        ]),
    )
    .unwrap();
    assert_eq!(state.text().line_count(), 1);
    let view = EditorView::<()>::new(state);
    let slots = view.gutter_slots(10..=10).unwrap();
    assert_eq!(slots, gutter_slots(view.state(), 10..=10).unwrap());
    assert_eq!(
        slots[0].spacer.as_ref().unwrap().content.as_deref(),
        Some("line 99")
    );
}
