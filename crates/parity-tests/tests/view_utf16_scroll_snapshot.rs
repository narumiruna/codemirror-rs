use std::sync::Arc;

use codemirror_rs::{
    Assoc, EditError,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, StateConfig, StateEffect, Text, TextInput,
        TransactionChanges, TransactionSpec,
        view::{
            CURSOR_SCROLL_MARGIN, CursorScrollMargin, EditorView, SCROLL_INTO_VIEW,
            SCROLL_SNAPSHOT, ScrollBlock, ScrollOffset, ScrollRequest, ScrollSnapshot,
            ScrollSnapshotGeometry, ScrollStrategy, ScrollTarget, TransactionStep,
        },
    },
};
use serde_json::Value;

fn pos(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn pixel(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn offset(value: &Value) -> ScrollOffset {
    ScrollOffset {
        x: pixel(&value["x"]),
        y: pixel(&value["y"]),
    }
}

fn block(value: &Value) -> ScrollBlock {
    ScrollBlock {
        from: pos(&value["from"]),
        top: pixel(&value["top"]),
    }
}

fn state(text: &Text) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        CURSOR_SCROLL_MARGIN.of(CursorScrollMargin { x: 7.0, y: 11.0 }),
    )
    .unwrap()
}

fn edit(len: usize, spec: &Value) -> ChangeSet {
    let (from, to, units): (usize, usize, Vec<u16>) = serde_json::from_value(spec.clone()).unwrap();
    ChangeSet::of(
        len,
        [Change::new(from..to, Text::from_units(&units).unwrap())],
    )
    .unwrap()
}

fn step(state: &EditorState, spec: &Value, effects: &[StateEffect]) -> TransactionStep {
    let changes = (!spec["edit"].is_null()).then(|| edit(state.text().len(), &spec["edit"]));
    let auto = spec["auto"] == true;
    let selection = auto.then(|| EditorSelection::single(7, 2));
    TransactionStep::apply(
        state
            .prepare_transaction(&[TransactionSpec {
                effects,
                changes: changes.as_ref().map(TransactionChanges::Prepared),
                selection: selection.as_ref(),
                scroll_into_view: auto,
                ..Default::default()
            }])
            .unwrap(),
    )
    .unwrap()
}

fn strategy(name: &str) -> ScrollStrategy {
    match name {
        "nearest" => ScrollStrategy::Nearest,
        "start" => ScrollStrategy::Start,
        "end" => ScrollStrategy::End,
        "center" => ScrollStrategy::Center,
        _ => panic!("unknown strategy: {name}"),
    }
}

#[test]
fn snapshots_match_pinned_chrome_capture_and_restore_requests() {
    let mut rows = include_str!("fixtures/view_utf16_scroll_snapshot.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let capture = rows.next().unwrap();
    assert_eq!(rows.clone().count(), 11);
    let lines: Vec<Vec<u16>> = serde_json::from_value(capture["lines"].clone()).unwrap();
    let source = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let short: Vec<u16> = serde_json::from_value(capture["short"].clone()).unwrap();
    let short = Text::from_units(&short).unwrap();
    let geometry = &capture["geometry"];
    let snapshot = ScrollSnapshot::capture(
        &source,
        ScrollSnapshotGeometry {
            offset: offset(&geometry["offset"]),
            padding_top: pixel(&geometry["paddingTop"]),
            viewport_from: pos(&geometry["viewportFrom"]),
            first_viewport_block: block(&geometry["firstViewportBlock"]),
        },
        |height| {
            assert_eq!(height, pixel(&capture["probe"]["height"]));
            Some(block(&capture["probe"]["block"]))
        },
    )
    .unwrap();
    assert_eq!(snapshot.anchor(), pos(&capture["anchor"]));

    let restore = SCROLL_SNAPSHOT.of(snapshot);
    assert!(restore.get(&SCROLL_INTO_VIEW).is_none());
    let join = edit(source.len(), &capture["join"]);
    let mapped = restore.map(join.desc()).unwrap();
    let interior = mapped.get(&SCROLL_SNAPSHOT).unwrap().anchor();
    assert_eq!(interior, pos(&capture["interior"]));
    let joined = join.apply(&source).unwrap();
    assert_eq!(
        joined.slice(interior - 1..interior + 1).unwrap().to_units(),
        [0xd83d, 0xde00]
    );
    let empty = ChangeSet::of(short.len(), []).unwrap();
    let empty_mapped = restore.map(empty.desc()).unwrap();
    assert_eq!(empty_mapped.get(&SCROLL_SNAPSHOT), Some(&snapshot));
    let mut target = ScrollTarget::new(EditorSelection::single(7, 2).main());
    target.x = ScrollStrategy::Center;
    target.y = ScrollStrategy::End;
    target.x_margin = 2.0;
    target.y_margin = 8.0;
    let reveal = SCROLL_INTO_VIEW.of(target);
    assert!(reveal.get(&SCROLL_SNAPSHOT).is_none());
    let phrase = StateConfig::default()
        .with_phrases(Arc::new(
            [(
                "test".encode_utf16().collect(),
                "changed".encode_utf16().collect(),
            )]
            .into_iter()
            .collect(),
        ))
        .append();

    for row in rows {
        let name = row["name"].as_str().unwrap();
        let mut view = if row["initial"] == true {
            EditorView::new_with_scroll(state(&short), ScrollRequest::Restore(snapshot))
        } else {
            EditorView::new(state(&source))
        };
        for batch in row["batches"].as_array().unwrap() {
            let mut next = view.state().clone();
            let mut reset = false;
            let steps: Vec<_> = batch
                .as_array()
                .unwrap()
                .iter()
                .map(|spec| {
                    let effects: Vec<_> = spec["effects"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|effect| match effect.as_str().unwrap() {
                            "restore" => restore.clone(),
                            "mapped" => mapped.clone(),
                            "reveal" => reveal.clone(),
                            "phrase" => {
                                reset = true;
                                phrase.clone()
                            }
                            _ => panic!("unknown effect: {effect}"),
                        })
                        .collect();
                    let step = step(&next, spec, &effects);
                    next = step.transaction().state.clone();
                    step
                })
                .collect();
            let count = steps.len();
            let update = view.update(steps).unwrap().unwrap();
            assert_eq!(update.transactions().len(), count, "{name}");
            assert!(view.state().same_snapshot(&next), "{name}");
            assert_eq!(update.view_reset(), reset, "{name}");
        }
        if let Some(reset) = row["reset"].as_str() {
            view.set_state(state(&short));
            assert_eq!(view.take_scroll_request(), None, "{name}");
            if reset == "restore" {
                view.dispatch(&[TransactionSpec {
                    effects: std::slice::from_ref(&empty_mapped),
                    ..Default::default()
                }])
                .unwrap();
            }
        }
        let targets = row["targets"].as_array().unwrap();
        match targets.as_slice() {
            [] => assert_eq!(view.take_scroll_request(), None, "{name}"),
            [target] if !target["restore"].is_null() => {
                let expected = &target["restore"];
                assert_eq!(view.take_scroll_target(), None, "{name}");
                let snapshot = view.take_scroll_snapshot().expect(name);
                assert_eq!(snapshot.anchor(), pos(&expected["anchor"]), "{name}");
                let planned = snapshot.plan_restore(view.state().text(), |anchor| {
                    assert_eq!(anchor, pos(&expected["anchor"]), "{name}");
                    Some(pixel(&expected["top"]))
                });
                assert_eq!(planned, Some(offset(&expected["assigned"])), "{name}");
            }
            [target] => {
                assert_eq!(view.take_scroll_snapshot(), None, "{name}");
                let target = &target["reveal"];
                let actual = view.take_scroll_target().expect(name);
                let assoc = match actual.range.assoc() {
                    None => 0,
                    Some(Assoc::Before) => -1,
                    Some(Assoc::After) => 1,
                };
                assert_eq!(
                    (
                        actual.range.anchor(),
                        actual.range.head(),
                        actual.x,
                        actual.y,
                        actual.x_margin,
                        actual.y_margin,
                        assoc
                    ),
                    (
                        pos(&target[0]),
                        pos(&target[1]),
                        strategy(target[2].as_str().unwrap()),
                        strategy(target[3].as_str().unwrap()),
                        pixel(&target[4]),
                        pixel(&target[5]),
                        target[6].as_i64().unwrap()
                    ),
                    "{name}"
                );
            }
            _ => panic!("expected at most one request: {name}"),
        }
        assert_eq!(view.take_scroll_request(), None, "{name}");
    }
}

#[test]
fn unit_geometry_validation_and_anchor_fallback() {
    let text = Text::from_units(&[65, 0xd83d, 0xde00, 0xd800]).unwrap();
    let valid = ScrollSnapshotGeometry {
        offset: ScrollOffset { x: -3.0, y: 2.0 },
        padding_top: 4.0,
        viewport_from: 3,
        first_viewport_block: ScrollBlock {
            from: 3,
            top: 202.0,
        },
    };
    let interior = ScrollBlock { from: 2, top: 12.0 };
    let at_height = |height| {
        assert_eq!(height, 10.0);
        Some(interior)
    };
    assert_eq!(
        ScrollSnapshot::capture(&text, valid, at_height)
            .unwrap()
            .anchor(),
        3
    );
    let past = ScrollSnapshotGeometry {
        first_viewport_block: ScrollBlock {
            top: 203.0,
            ..valid.first_viewport_block
        },
        ..valid
    };
    let snapshot = ScrollSnapshot::capture(&text, past, at_height).unwrap();
    assert_eq!(snapshot.anchor(), 2);
    assert_eq!(
        snapshot.plan_restore(&text, |anchor| {
            assert_eq!(anchor, 2);
            Some(4.0)
        }),
        Some(ScrollOffset { x: -3.0, y: -6.0 })
    );
    let short = Text::from_units(&[0xdc00]).unwrap();
    assert_eq!(snapshot.clip(&short).anchor(), 1);
    assert_eq!(
        snapshot.plan_restore(&short, |anchor| {
            assert_eq!(anchor, 1);
            Some(4.0)
        }),
        Some(ScrollOffset { x: -3.0, y: -6.0 })
    );
    assert_eq!(snapshot.plan_restore(&text, |_| None), None);
    assert_eq!(snapshot.plan_restore(&text, |_| Some(f64::INFINITY)), None);
    assert_eq!(
        snapshot.map(
            ChangeSet::of(1, [Change::new(0..1, Text::from_units(&[]).unwrap())])
                .unwrap()
                .desc()
        ),
        None
    );

    for invalid in [
        ScrollSnapshotGeometry {
            offset: ScrollOffset {
                x: f64::NAN,
                ..valid.offset
            },
            ..valid
        },
        ScrollSnapshotGeometry {
            padding_top: -1.0,
            ..valid
        },
        ScrollSnapshotGeometry {
            viewport_from: 5,
            ..valid
        },
        ScrollSnapshotGeometry {
            first_viewport_block: ScrollBlock { from: 5, top: 0.0 },
            ..valid
        },
    ] {
        assert_eq!(
            ScrollSnapshot::capture(&text, invalid, |_| panic!("invalid input")),
            None
        );
    }
    for invalid in [
        None,
        Some(ScrollBlock { from: 5, top: 0.0 }),
        Some(ScrollBlock {
            top: f64::NEG_INFINITY,
            ..interior
        }),
    ] {
        assert_eq!(ScrollSnapshot::capture(&text, valid, |_| invalid), None);
    }
}

#[test]
fn rejected_batch_leaves_the_restore_queued() {
    let doc = Text::from_units(&[0xd83d, 0xde00, 0xdc00]).unwrap();
    let snapshot = ScrollSnapshot::capture(
        &doc,
        ScrollSnapshotGeometry {
            offset: ScrollOffset::default(),
            padding_top: 4.0,
            viewport_from: 0,
            first_viewport_block: ScrollBlock { from: 0, top: 0.0 },
        },
        |_| Some(ScrollBlock { from: 1, top: 0.0 }),
    )
    .unwrap();
    let start = state(&doc);
    let mut view = EditorView::new_with_scroll(start.clone(), ScrollRequest::Restore(snapshot));
    let effects = [SCROLL_INTO_VIEW.of(ScrollTarget::at(0))];
    let first = step(&start, &Value::Null, &effects);
    let stale = step(&start, &Value::Null, &[]);
    assert!(matches!(
        view.update([first, stale]),
        Err(EditError::MismatchedSnapshot)
    ));
    assert!(view.state().same_snapshot(&start));
    assert_eq!(
        view.take_scroll_request(),
        Some(ScrollRequest::Restore(snapshot))
    );
    assert_eq!(view.take_scroll_request(), None);
}
