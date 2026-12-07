use codemirror_merge::{Side, stock as cm};
use codemirror_state::{
    EditError,
    utf16::{EditorSelection, StateConfig, TextInput, TransactionFilterResult},
};
use std::sync::atomic::{AtomicBool, Ordering};
#[path = "fixtures/frame_copy.rs"]
mod frame_copy;

#[test]
fn measured_frames_arm_a_later_copy() {
    for (side, heights, name) in [
        (Side::A, [20., 20.], "frame-copy-a"),
        (Side::B, [40., 20.], "frame-copy-b"),
    ] {
        let scene = frame_copy::FrameCopy::new(side);
        let p = &scene.pair;
        let stale = p.a.state();
        for first in [true, false, false] {
            let actual = std::array::from_fn(|i| {
                heights[i]
                    + [&p.a, &p.b][i]
                        .spacers()
                        .unwrap()
                        .iter()
                        .map(|s| s.height)
                        .sum::<f64>()
            });
            frame_copy::measure(p, [100.; 2], [0.; 2], actual, first);
        }
        assert!(matches!(
            p.align_measured([&stale, &p.b.state()], [0.; 2], heights, |_, _| Some(0.)),
            Err(EditError::MismatchedSnapshot)
        ));
        let id = p
            .update_revert_controls([0..1, 0..1], |_| Some(0.))
            .unwrap()
            .pop()
            .unwrap()
            .id;
        let row = format!("{name}\t{}", scene.click(&id));
        assert!(
            include_str!("fixtures/live_merge.tsv")
                .lines()
                .any(|s| s == row),
            "{row}"
        );
    }
}

#[test]
fn a_mapped_block_changes_height_only_on_its_line() {
    use codemirror_state::utf16::{Change, ChangeSet, Text, TransactionChanges, TransactionSpec};
    use codemirror_view::view::utf16::update_listener;
    use std::sync::{Arc, Mutex};
    let flags = Arc::new(Mutex::new(Vec::new()));
    let log = flags.clone();
    let saved = Arc::new(Mutex::new(None));
    let capture = saved.clone();
    let pane = |doc, extensions| cm::PaneConfig {
        doc: TextInput::Units(doc),
        selection: EditorSelection::single(0, 0),
        extensions,
    };
    let a: Vec<_> = "common\nA".encode_utf16().collect();
    let b: Vec<_> = "common\nB".encode_utf16().collect();
    let p = cm::MergeView::from_panes(
        pane(
            &a,
            update_listener(move |u| {
                log.lock().unwrap().push(u.height_changed());
                if let Some(effect) = u
                    .transactions()
                    .first()
                    .and_then(|s| s.transaction().effects.first())
                {
                    capture
                        .lock()
                        .unwrap()
                        .get_or_insert_with(|| effect.clone());
                }
                Ok(())
            }),
        ),
        pane(&b, Default::default()),
        Default::default(),
    )
    .unwrap();
    p.align_measured([&p.a.state(), &p.b.state()], [0.; 2], [40.; 2], |_, _| {
        Some(0.)
    })
    .unwrap();
    let effect = saved.lock().unwrap().clone().unwrap();
    let entry = || {
        (
            flags.lock().unwrap().pop().unwrap(),
            p.a.spacers().unwrap()[0].position,
        )
    };
    let spec = TransactionSpec {
        effects: std::slice::from_ref(&effect),
        ..Default::default()
    };
    p.a.dispatch(std::slice::from_ref(&spec)).unwrap();
    let first = entry();
    let insert = ChangeSet::of(8, [Change::new(0..0, Text::from_units(&[33]).unwrap())]).unwrap();
    p.a.dispatch(&[
        spec,
        TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&insert)),
            sequential: true,
            ..Default::default()
        },
    ])
    .unwrap();
    let row = format!(
        "replayed-spacer-frame\t{}",
        serde_json::json!([first, entry()])
    );
    assert!(
        include_str!("fixtures/live_merge.tsv")
            .lines()
            .any(|s| s == row),
        "{row}"
    );
    let reset = ChangeSet::of(9, [Change::new(0..1, Text::default())]).unwrap();
    p.a.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&reset)),
        ..Default::default()
    }])
    .unwrap();
    let mut trace = Vec::new();
    for (r, ch) in [(0..1, 120), (0..0, 33), (8..9, 90), (9..9, 63)] {
        let edit = ChangeSet::of(
            p.a.state().text().len(),
            [Change::new(r, Text::from_units(&[ch]).unwrap())],
        )
        .unwrap();
        p.a.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&edit)),
            ..Default::default()
        }])
        .unwrap();
        trace.push(entry());
    }
    let row = format!("mapped-eof-frame\t{}", serde_json::json!(trace));
    assert!(
        include_str!("fixtures/live_merge.tsv")
            .lines()
            .any(|s| s == row),
        "{row}"
    );
}

#[test]
fn frame_listener_failure_stops_only_its_pane() {
    use codemirror_state::utf16::Extension;
    use codemirror_view::view::utf16::{
        ViewException, ViewMeasurements, Viewport, exception_sink, update_listener,
    };
    use std::sync::{Arc, Mutex};
    let trace = Arc::new(Mutex::new(Vec::new()));
    let pane = |side: &'static str| {
        let first = trace.clone();
        let next = trace.clone();
        let sink = trace.clone();
        cm::PaneConfig {
            doc: TextInput::Units(if side == "a" { &[65] } else { &[66] }),
            selection: EditorSelection::single(0, 0),
            extensions: Extension::group([
                exception_sink(move |_| sink.lock().unwrap().push("sink".into())),
                update_listener(move |u| {
                    first
                        .lock()
                        .unwrap()
                        .push(format!("{side}{}", u.transactions().len()));
                    if side == "a" && u.transactions().is_empty() {
                        return Err(ViewException::new("frame failure"));
                    }
                    Ok(())
                }),
                update_listener(move |u| {
                    next.lock()
                        .unwrap()
                        .push(format!("next-{side}{}", u.transactions().len()));
                    Ok(())
                }),
            ]),
        }
    };
    let p = cm::MergeView::from_panes(pane("a"), pane("b"), Default::default()).unwrap();
    for v in [&p.a, &p.b] {
        let state = v.state();
        match v.report_measured_layout(
            &state,
            Viewport::complete(state.text()),
            ViewMeasurements {
                scroller_size: [100., 20.],
                content_width: 100.,
                scale: [1.; 2],
                vertical_padding: [0.; 2],
                block_heights_changed: true,
                text_metrics_changed: true,
            },
        ) {
            Err(cm::MeasurementError::Listener(e)) => {
                assert_eq!(e.message, "frame failure");
                trace.lock().unwrap().push("window".into());
            }
            result => result.unwrap(),
        }
    }
    p.align_measured([&p.a.state(), &p.b.state()], [0.; 2], [20.; 2], |_, _| {
        Some(0.)
    })
    .unwrap();
    let row = format!("frame-listener-error\t{}", trace.lock().unwrap().join(","));
    assert!(
        include_str!("fixtures/live_merge.tsv")
            .lines()
            .any(|s| s == row),
        "{row}"
    );
}

#[test]
fn a_filtered_adjustment_does_not_install_the_planned_spacer() {
    let init = AtomicBool::new(true);
    let cfg = StateConfig::default().with_transaction_filter(move |_, mut tr| {
        if !init.swap(false, Ordering::SeqCst) {
            tr.effects.clear();
        }
        Ok(TransactionFilterResult::Transaction(tr))
    });
    let pane = |extensions| cm::PaneConfig {
        doc: TextInput::Units(&[65]),
        selection: EditorSelection::single(0, 0),
        extensions,
    };
    let p = cm::MergeView::from_panes(
        pane(cfg.into()),
        pane(Default::default()),
        Default::default(),
    )
    .unwrap();
    frame_copy::measure(&p, [100.; 2], [0.; 2], [20.; 2], true);
    assert!(p.a.spacers().unwrap().is_empty());
}
