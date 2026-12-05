use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Precedence, Transaction,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, PhraseMap,
        StateConfig, Text, TextInput, TransactionChanges, TransactionSpec,
        view::{
            ANNOUNCE, EditorView, ViewException, ViewMeasurements, Viewport, exception_sink,
            focus_change_effect, update_listener,
        },
    },
};
use serde_json::{Value, json};

#[test]
fn resulting_configuration_receives_updates_unless_phrases_reset_the_view() {
    let listeners = Compartment::new();
    let phrases = Compartment::new();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let see = |label| {
        let calls = calls.clone();
        update_listener(move |report| {
            let events: Vec<_> = report
                .transactions()
                .iter()
                .map(|step| {
                    step.transaction()
                        .annotation(Transaction::user_event_annotation())
                })
                .collect();
            calls.lock().unwrap().push(json!([
                label,
                report.doc_changed(),
                report.selection_set(),
                events,
                report.state().slice_doc(0..1).unwrap()
            ]));
            if label == "first" {
                Err(ViewException::new("listener problem"))
            } else {
                Ok(())
            }
        })
    };
    let stock = Extension::group([see("last"), see("first").with_precedence(Precedence::High)]);
    let translation = Arc::new(PhraseMap::from([(
        "label".encode_utf16().collect(),
        vec![0xdc00],
    )]));
    let registration = |map| Extension::from(StateConfig::default().with_phrases(map));
    let a = registration(translation.clone());
    let b = registration(translation);
    let units = [0xd800, 97];
    let start = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        Extension::group([
            listeners.of(stock.clone()),
            phrases.of(Extension::default()),
            exception_sink({
                let calls = calls.clone();
                move |error| {
                    assert_eq!(error.context, Some("view update listener"));
                    calls.lock().unwrap().push(json!(["sink", error.message]));
                }
            }),
            exception_sink(|_| panic!("only the first sink should run"))
                .with_precedence(Precedence::Low),
        ]),
    )
    .unwrap();
    let mut view = EditorView::new(start);
    for line in include_str!("fixtures/utf16_view_listeners.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let effect = match name {
            "replace listener" => Some(listeners.reconfigure(see("replacement"))),
            "restore listeners" => Some(listeners.reconfigure(stock.clone())),
            "install phrase map" | "remove duplicate registration" => {
                Some(phrases.reconfigure(a.clone()))
            }
            "replace registration with same map" => Some(phrases.reconfigure(b.clone())),
            "add another registration for same map" => {
                Some(phrases.reconfigure(Extension::group([a.clone(), b.clone()])))
            }
            "swap two identical inputs" => {
                Some(phrases.reconfigure(Extension::group([b.clone(), a.clone()])))
            }
            _ => None,
        };
        if name == "set state" {
            let start = view.state();
            let selection = EditorSelection::single(1, 1);
            let selected = start
                .update(
                    &ChangeSet::of(start.text().len(), []).unwrap(),
                    Some(selection),
                )
                .unwrap()
                .state;
            view.set_state(selected);
        } else if name == "empty batch" {
            assert!(view.update([]).unwrap().is_none());
        } else {
            let changes = (name == "accepted edit").then(|| {
                ChangeSet::of(
                    view.state().text().len(),
                    [Change::new(0..1, Text::from_lines(&[&[0xdc00]]).unwrap())],
                )
                .unwrap()
            });
            let report = view
                .dispatch(&[TransactionSpec {
                    effects: effect.as_slice(),
                    changes: changes.as_ref().map(TransactionChanges::Prepared),
                    user_event: match name {
                        "plain transaction" => Some("test"),
                        "accepted edit" => Some("input.type"),
                        _ => None,
                    },
                    ..TransactionSpec::default()
                }])
                .unwrap();
            assert_eq!(
                report.view_reset(),
                matches!(
                    name,
                    "install phrase map"
                        | "add another registration for same map"
                        | "remove duplicate registration"
                )
            );
        }
        assert_eq!(
            json!(std::mem::take(&mut *calls.lock().unwrap())),
            row["calls"],
            "{name}"
        );
        assert_eq!(
            json!(view.state().text().to_lines()),
            row["lines"],
            "{name}"
        );
        assert_eq!(
            json!(view.state().config().phrase_maps().len()),
            row["phraseMaps"],
            "{name}"
        );
    }
}

#[test]
fn observers_see_the_accepted_focus_and_layout_once() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let extension = Extension::group([
        focus_change_effect(|_, focused| focused.then(|| ANNOUNCE.of(vec![0xd800]))),
        update_listener({
            let seen = seen.clone();
            move |update| {
                seen.lock().unwrap().push((
                    update.focus_changed(),
                    update.focused(),
                    update.transactions().len(),
                    update.geometry_changed(),
                    update.viewport_changed(),
                ));
                Ok(())
            }
        }),
    ]);
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd800, 65]),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap();
    let mut view = EditorView::new(state);
    assert!(view.set_focus(true).unwrap().unwrap().focused());
    assert!(view.set_focus(true).unwrap().is_none());
    let first = Viewport::new(view.state().text(), 0..1, []).unwrap();
    assert!(view.set_viewport(first).unwrap().is_some());
    let interval_only = Viewport::new(view.state().text(), 0..2, []).unwrap();
    assert!(view.set_viewport(interval_only.clone()).unwrap().is_some());
    let measured = ViewMeasurements {
        scroller_size: [80.0, 60.0],
        content_width: 75.0,
        scale: [1.0, 1.0],
        vertical_padding: [0.0, 0.0],
        block_heights_changed: false,
        text_metrics_changed: false,
    };
    assert!(
        view.set_measured_layout(interval_only.clone(), measured)
            .unwrap()
            .is_some()
    );
    assert!(
        view.set_measured_layout(interval_only, measured)
            .unwrap()
            .is_none()
    );
    assert!(!view.set_focus(false).unwrap().unwrap().focused());
    assert_eq!(
        *seen.lock().unwrap(),
        [
            (true, true, 1, false, false),
            (false, true, 0, false, true),
            (false, true, 0, true, false),
            (true, false, 0, false, false),
        ]
    );
}
