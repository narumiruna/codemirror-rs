//! Compare custom gutter spacer transitions with the pinned view callback trace.

use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditError, EditorSelection, EditorState, Extension, Transaction,
    view::{
        EditorView,
        gutters::{
            GutterConfig, GutterMarker, GutterSide, gutter_slots, gutter_with_spacer_update,
        },
    },
};
use serde_json::{Value, json};

type Calls = Arc<Mutex<Vec<Value>>>;

fn counter(calls: &Calls, name: &'static str, side: GutterSide, seed: u32) -> Extension {
    let initial_calls = calls.clone();
    let calls = calls.clone();
    gutter_with_spacer_update(
        GutterConfig {
            class: "fixture-spacer".into(),
            side,
            spacer: Some(Arc::new(move |_| {
                initial_calls.lock().unwrap().push(json!(["initial", name]));
                GutterMarker::text(seed.to_string())
            })),
            ..Default::default()
        },
        move |previous, update| {
            let previous: u32 = previous.content.as_deref().unwrap().parse().unwrap();
            calls.lock().unwrap().push(json!([
                "update",
                name,
                previous,
                update.doc_changed(),
                update.selection_set
            ]));
            let advance = name != "b" || update.doc_changed();
            GutterMarker::text((previous + u32::from(advance)).to_string())
        },
    )
}

fn dispatch(view: &mut EditorView<()>, transaction: Transaction) {
    view.update(transaction, (), |_| (None, ())).unwrap();
}

fn edit(view: &mut EditorView<()>, change: (std::ops::Range<usize>, &str)) {
    let changes = view.state().changes([change]).unwrap();
    dispatch(view, Transaction::new(changes));
}

fn configure(view: &mut EditorView<()>, extensions: &[Extension]) {
    let effect = Extension::group(extensions.iter().cloned()).reconfigure();
    dispatch(view, Transaction::default().with_effects([effect]));
}

#[test]
fn matches_pinned_custom_spacer_lifecycle() {
    let calls = Calls::default();
    let a = counter(&calls, "a", GutterSide::Before, 0);
    let b = counter(&calls, "b", GutterSide::After, 10);
    let c = counter(&calls, "c", GutterSide::Before, 100);
    let no_initial = gutter_with_spacer_update(GutterConfig::default(), |_, _| {
        panic!("update without an initial spacer")
    });
    let original =
        EditorState::with_extensions("initial", Extension::group([a.clone(), b.clone()])).unwrap();
    let mut view = EditorView::new(original.clone());
    let mut expected = include_str!("fixtures/view_gutter_spacer.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let mut record = |step: &str, view: &EditorView<()>| {
        let slots: Vec<_> = view
            .gutter_slots(1..=1)
            .unwrap()
            .into_iter()
            .map(|slot| {
                assert!(slot.rows.is_empty());
                let side = match slot.side {
                    GutterSide::Before => "before",
                    GutterSide::After => "after",
                };
                json!([side, slot.spacer.and_then(|marker| marker.content)])
            })
            .collect();
        let calls = std::mem::take(&mut *calls.lock().unwrap());
        assert_eq!(
            json!({"step": step, "calls": calls, "slots": slots}),
            expected.next().unwrap(),
            "{step}"
        );
    };

    record("initial", &view);
    edit(&mut view, (0..0, "x\n"));
    record("insert", &view);
    dispatch(
        &mut view,
        Transaction::default().with_selection(EditorSelection::single(1, 1)),
    );
    record("selection", &view);
    edit(&mut view, (0..2, ""));
    record("delete", &view);
    configure(
        &mut view,
        &[b.clone(), c.clone(), a.clone(), no_initial.clone()],
    );
    record("add and reorder", &view);
    configure(&mut view, &[b.clone(), a.clone(), c, no_initial]);
    record("swap same-class slots", &view);
    configure(&mut view, std::slice::from_ref(&b));
    record("remove", &view);
    configure(&mut view, &[a.clone(), b.clone()]);
    record("readd", &view);
    configure(&mut view, &[]);
    record("remove all", &view);
    configure(&mut view, &[a, b]);
    record("install again", &view);
    dispatch(&mut view, Transaction::default());
    record("empty transaction", &view);
    view.set_state(original.clone());
    record("replace state", &view);
    let second = EditorView::new(original);
    record("second view", &second);
    edit(&mut view, (0..0, "!"));
    record("first view edit", &view);
    record("second view unchanged", &second);
    assert!(expected.next().is_none());

    // Native-only: projections and rejected updates must not advance the spacer.
    let sample_only = std::ops::RangeInclusive::new(2, 1);
    let before = view.gutter_slots(sample_only.clone()).unwrap();
    assert!(matches!(
        view.gutter_slots(0..=0),
        Err(EditError::InvalidRange)
    ));
    let rejected = view.update_checked(
        Transaction::default(),
        (),
        |_| Err(EditError::InvalidRange),
        |_| unreachable!(),
    );
    assert!(matches!(rejected, Err(EditError::InvalidRange)));
    assert_eq!(view.gutter_slots(sample_only.clone()).unwrap(), before);
    assert!(calls.lock().unwrap().is_empty());

    // A state snapshot still computes initial samples independently of its view.
    let stateless = gutter_slots(view.state(), sample_only).unwrap();
    assert_eq!(stateless[0].spacer, Some(GutterMarker::text("0")));
    assert_eq!(before[0].spacer, Some(GutterMarker::text("1")));
}
