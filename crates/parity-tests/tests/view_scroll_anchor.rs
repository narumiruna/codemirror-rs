use codemirror_rs::{
    Change, ChangeSet, EditError, EditorState, Transaction, transaction_filter, utf16 as units,
    view::{
        EditorView, SCROLL_INTO_VIEW, SCROLL_SNAPSHOT, ScrollAnchorAdjustment,
        ScrollAnchorGeometry, ScrollBlock, ScrollOffset, ScrollRequest, ScrollSnapshot,
        ScrollSnapshotGeometry, ScrollStrategy, ScrollTarget,
    },
};
use serde_json::Value;

fn px(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn position(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn block(value: &Value) -> ScrollBlock {
    ScrollBlock {
        from: position(&value["from"]),
        top: px(&value["top"]),
    }
}

fn geometry(value: &Value) -> ScrollAnchorGeometry {
    ScrollAnchorGeometry {
        scroll_top: px(&value["scrollTop"]),
        scroll_height: px(&value["scrollHeight"]),
        client_height: px(&value["clientHeight"]),
        scale_y: px(&value["scaleY"]),
        height_map_height: px(&value["heightMapHeight"]),
        padding_top: px(&value["paddingTop"]),
        viewport_from: position(&value["viewportFrom"]),
        first_viewport_block: block(&value["firstViewportBlock"]),
    }
}

fn edit(from: usize, to: usize, insert: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap())
}

fn expected_adjustment(row: &Value, explicit: bool) -> Option<ScrollAnchorAdjustment> {
    let name = row["name"].as_str().unwrap();
    match row["writes"].as_array().unwrap().as_slice() {
        [] => None,
        [write] if write["explicit"] == true => {
            assert!(explicit);
            None
        }
        [write] if row["layout"]["anchor"].is_null() => {
            assert_eq!(write["value"], write["scrollHeight"], "{name}");
            Some(ScrollAnchorAdjustment::ToBottom)
        }
        [write] => Some(ScrollAnchorAdjustment::By(
            px(&write["value"]) - px(&write["before"]),
        )),
        _ => panic!("unexpected additional scroll write: {name}"),
    }
}

#[test]
fn fixed_scroller_anchor_lifecycle_matches_pinned_layout_writes() {
    let mut lines = include_str!("fixtures/view_scroll_anchor.jsonl").lines();
    let first: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let mut count = 0;
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        if !row["unitEdits"].is_null() {
            continue;
        }
        count += 1;
        let name = row["name"].as_str().unwrap();
        let before = geometry(&row["before"]);
        let mut view = EditorView::<()>::new(EditorState::new(first["doc"].as_str().unwrap()));
        let probe = &row["probe"];
        let mut captured = false;
        if row["measureOnly"] != true {
            assert!(view.capture_scroll_anchor(before, |height| {
                captured = true;
                assert_eq!(height, px(&probe["height"]), "{name}: update probe");
                Some(block(&probe["block"]))
            }));
        }
        assert_eq!(captured, !probe.is_null(), "{name}: capture lookup");
        let changes = &row["changes"];
        let mut tr = if changes.is_null() {
            Transaction::default()
        } else {
            edit(
                position(&changes["from"]),
                position(&changes["to"]),
                changes["insert"].as_str().unwrap(),
            )
        };
        let explicit = row["reveal"] == true || row["snapshot"] == true;
        if row["reveal"] == true {
            tr = tr.with_effects([SCROLL_INTO_VIEW.of(ScrollTarget {
                y: ScrollStrategy::Start,
                ..ScrollTarget::at(0)
            })]);
        } else if row["snapshot"] == true {
            let snapshot = ScrollSnapshot::capture(
                view.state().text(),
                ScrollSnapshotGeometry {
                    offset: ScrollOffset {
                        x: 0.0,
                        y: before.scroll_top,
                    },
                    padding_top: before.padding_top,
                    viewport_from: before.viewport_from,
                    first_viewport_block: before.first_viewport_block,
                },
                |_| Some(block(&probe["block"])),
            )
            .unwrap();
            tr = tr.with_effects([SCROLL_SNAPSHOT.of(snapshot)]);
        }
        if row["measureOnly"] != true {
            view.update(tr, (), |_| (None, ())).unwrap();
        }

        let pre_measure = geometry(&row["preMeasure"]);
        let measure_probe = &row["measureProbe"];
        let mut recaptured = false;
        let ready = view.prepare_scroll_anchor(pre_measure, |height| {
            recaptured = true;
            assert_eq!(
                height,
                px(&measure_probe["height"]),
                "{name}: measure probe"
            );
            Some(block(&measure_probe["block"]))
        });
        assert_eq!(ready, !explicit, "{name}: reveal priority");
        assert_eq!(
            recaptured,
            !measure_probe.is_null(),
            "{name}: recapture lookup"
        );
        let pending = view.take_scroll_request();
        if row["reveal"] == true {
            assert!(matches!(pending, Some(ScrollRequest::Reveal(_))));
        } else if row["snapshot"] == true {
            assert!(matches!(pending, Some(ScrollRequest::Restore(_))));
        } else {
            assert!(pending.is_none());
        }

        let layout = &row["layout"];
        let mut checked = false;
        let adjustment = view.take_scroll_anchor_adjustment(
            px(&layout["scaleY"]),
            px(&layout["heightMapHeight"]),
            |position_after| {
                checked = true;
                assert_eq!(
                    position_after,
                    position(&layout["anchor"]),
                    "{name}: anchor"
                );
                if !recaptured {
                    assert_eq!(
                        position_after,
                        position(&row["anchor"]),
                        "{name}: mapped anchor"
                    );
                }
                Some(px(&layout["anchorTop"]))
            },
        );
        assert_eq!(checked, !explicit && !layout["anchor"].is_null(), "{name}");
        assert_eq!(
            adjustment,
            expected_adjustment(&row, explicit),
            "{name}: requested scroll movement"
        );
        assert_eq!(
            view.take_scroll_anchor_adjustment(1.0, 0.0, |_| unreachable!()),
            None
        );
    }
    assert_eq!(count, 16);
}

fn unit_text(lines: &[Vec<u16>]) -> units::Text {
    units::Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

#[test]
fn lossless_anchor_matches_pinned_writes_with_stored_breaks_and_surrogates() {
    let mut rows = include_str!("fixtures/view_scroll_anchor.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let lines: Vec<Vec<u16>> =
        serde_json::from_value(rows.next().unwrap()["unitLines"].clone()).unwrap();
    let text = unit_text(&lines);
    let source = units::EditorState::new(text, units::EditorSelection::single(0, 0)).unwrap();
    let mut interiors = 0;
    let mut count = 0;
    for row in rows {
        let Some(edits) = row["unitEdits"].as_array() else {
            continue;
        };
        count += 1;
        let name = row["name"].as_str().unwrap();
        let mut view = units::view::EditorView::new(source.clone());
        let probe = &row["probe"];
        assert!(
            view.capture_scroll_anchor(geometry(&row["before"]), |height| {
                assert_eq!(height, px(&probe["height"]), "{name}");
                Some(block(&probe["block"]))
            })
        );
        let mut state = source.clone();
        let mut batch = Vec::new();
        for edit in edits {
            let (from, to, lines): (usize, usize, Vec<Vec<u16>>) =
                serde_json::from_value(edit.clone()).unwrap();
            let changes = units::ChangeSet::of(
                state.text().len(),
                [units::Change::new(from..to, unit_text(&lines))],
            )
            .unwrap();
            let step = units::view::TransactionStep::apply(
                state
                    .prepare_transaction(&[units::TransactionSpec {
                        changes: Some(units::TransactionChanges::Prepared(&changes)),
                        ..Default::default()
                    }])
                    .unwrap(),
            )
            .unwrap();
            state = step.transaction().state.clone();
            batch.push(step);
        }
        assert_eq!(
            view.update(batch).unwrap().unwrap().transactions().len(),
            edits.len()
        );
        assert!(
            view.prepare_scroll_anchor(geometry(&row["preMeasure"]), |_| {
                panic!("{name}: anchor must survive measurement preparation")
            })
        );
        let result = view.state().text().clone();
        let layout = &row["layout"];
        let adjustment = view.take_scroll_anchor_adjustment(
            px(&layout["scaleY"]),
            px(&layout["heightMapHeight"]),
            |pos| {
                assert_eq!(pos, position(&row["anchor"]), "{name}: mapped anchor");
                assert_eq!(pos, position(&layout["anchor"]), "{name}: measured anchor");
                if row["surrogateInterior"] == true {
                    interiors += 1;
                    assert_eq!(
                        result.slice(pos - 1..pos + 1).unwrap().to_units(),
                        [0xd83d, 0xde00]
                    );
                }
                Some(px(&layout["anchorTop"]))
            },
        );
        assert_eq!(adjustment, expected_adjustment(&row, false), "{name}");
        assert_eq!(
            view.take_scroll_anchor_adjustment(1.0, 0.0, |_| unreachable!()),
            None
        );
    }
    assert_eq!((count, interiors), (2, 1));
}

fn sample() -> ScrollAnchorGeometry {
    ScrollAnchorGeometry {
        scroll_top: 10.0,
        scroll_height: 250.0,
        client_height: 20.0,
        scale_y: 1.0,
        height_map_height: 250.0,
        padding_top: 0.0,
        viewport_from: 0,
        first_viewport_block: ScrollBlock { from: 0, top: 0.0 },
    }
}

#[test]
fn rejected_batch_leaves_anchor_in_place_and_accepted_changes_map_it() {
    let state = EditorState::with_extensions(
        "😀\nxyz",
        transaction_filter(|_, tr| {
            if tr.user_event() == Some("rewrite") {
                Ok(edit(0, 0, "é\n"))
            } else {
                Ok(tr)
            }
        }),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let capture = |view: &mut EditorView<()>| {
        assert!(view.capture_scroll_anchor(sample(), |_| Some(ScrollBlock { from: 5, top: 20.0 })));
    };
    let check = |view: &mut EditorView<()>, offset, top| {
        assert!(view.prepare_scroll_anchor(sample(), |_| unreachable!()));
        view.take_scroll_anchor_adjustment(1.0, 250.0, |p| {
            assert_eq!(p, offset);
            Some(top)
        })
    };
    let first = || edit(0, 0, "a").with_user_event("rewrite");
    capture(&mut view);
    assert_eq!(
        view.update_batch([first(), edit(1, 1, "!")], ()),
        Err(EditError::InvalidRange)
    );
    assert_eq!(check(&mut view, 5, 19.0), None);
    capture(&mut view);
    view.update_batch([first(), edit(0, 0, "b\n")], ()).unwrap();
    assert_eq!(view.state().text().as_str(), "b\né\n😀\nxyz");
    assert_eq!(
        check(&mut view, 10, 60.0),
        Some(ScrollAnchorAdjustment::By(40.0))
    );
}

#[test]
fn viewport_fallback_uses_the_strict_200_unit_cutoff() {
    let mut view = EditorView::<()>::new(EditorState::new("a\nb\nc"));
    for (first_top, expected_pos) in [(210.0, 2), (211.0, 0)] {
        let first = ScrollBlock {
            from: 2,
            top: first_top,
        };
        let geometry = ScrollAnchorGeometry {
            viewport_from: 2,
            first_viewport_block: first,
            ..sample()
        };
        assert!(view.capture_scroll_anchor(geometry, |_| Some(ScrollBlock { from: 0, top: 0.0 })));
        assert_eq!(
            view.take_scroll_anchor_adjustment(1.0, 250.0, |pos| {
                assert_eq!(pos, expected_pos);
                Some(if pos == 0 { 2.0 } else { first_top + 2.0 })
            }),
            Some(ScrollAnchorAdjustment::By(2.0))
        );
    }
}

#[test]
fn invalid_samples_state_replacement_and_automatic_reveal_discard_the_anchor() {
    let mut view = EditorView::<()>::new(EditorState::new("a😀b"));
    let capture = |view: &mut EditorView<()>| {
        assert!(view.capture_scroll_anchor(sample(), |_| Some(ScrollBlock { from: 1, top: 20.0 })));
    };
    let no_adjustment = |view: &mut EditorView<()>| {
        assert_eq!(
            view.take_scroll_anchor_adjustment(1.0, 250.0, |_| unreachable!()),
            None
        );
    };
    capture(&mut view);
    assert!(!view.capture_scroll_anchor(sample(), |_| Some(ScrollBlock { from: 2, top: 20.0 })));
    no_adjustment(&mut view);
    capture(&mut view);
    view.set_state(EditorState::new("a😀b"));
    no_adjustment(&mut view);
    capture(&mut view);
    view.update(Transaction::default().with_scroll_into_view(), (), |_| {
        (None, ())
    })
    .unwrap();
    assert!(view.take_scroll_target().is_some());
    no_adjustment(&mut view);
    view.update(Transaction::default().with_scroll_into_view(), (), |_| {
        (None, ())
    })
    .unwrap();
    assert!(!view.capture_scroll_anchor(sample(), |_| unreachable!()));
}
