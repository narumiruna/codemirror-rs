use std::sync::Arc;

use codemirror_state::{
    EditError, Transaction,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, EditorSelection, EditorState, StateConfig, Text,
        TextInput, TransactionChanges, TransactionSpec,
    },
};
use codemirror_view::view::utf16::{
    EditorView, SCROLL_INTO_VIEW, SCROLL_SNAPSHOT, ScrollAnchorAdjustment, ScrollAnchorGeometry,
    ScrollBlock, ScrollOffset, ScrollRequest, ScrollSnapshot, ScrollSnapshotGeometry, ScrollTarget,
    TransactionStep,
};

fn doc() -> Text {
    Text::from_lines(&[&[65, 0xd83d, 0xde00, 66], &[90]]).unwrap()
}

fn state() -> EditorState {
    EditorState::new(doc(), EditorSelection::single(0, 0)).unwrap()
}

fn sample() -> ScrollAnchorGeometry {
    ScrollAnchorGeometry {
        scroll_top: 10.0,
        scroll_height: 250.0,
        client_height: 20.0,
        scale_y: 1.0,
        height_map_height: 250.0,
        padding_top: 3.0,
        viewport_from: 0,
        first_viewport_block: ScrollBlock { from: 0, top: 0.0 },
    }
}

fn capture_interior(view: &mut EditorView) {
    assert!(view.capture_scroll_anchor(sample(), |height| {
        assert_eq!(height, 19.0);
        Some(ScrollBlock { from: 2, top: 20.0 })
    }));
}

fn assert_adjustment_at(view: &mut EditorView, expected_pos: usize) {
    assert_eq!(
        view.take_scroll_anchor_adjustment(1.0, 250.0, |pos| {
            assert_eq!(pos, expected_pos);
            Some(40.0)
        }),
        Some(ScrollAnchorAdjustment::By(20.0))
    );
    assert_no_adjustment(view);
}

fn assert_no_adjustment(view: &mut EditorView) {
    assert_eq!(
        view.take_scroll_anchor_adjustment(1.0, 250.0, |_| unreachable!()),
        None
    );
}

#[test]
fn geometry_positions_use_unit_bounds_and_stale_samples_are_replaced() {
    let mut view = EditorView::new(state());
    let len = view.state().text().len();
    capture_interior(&mut view);
    assert!(view.prepare_scroll_anchor(
        ScrollAnchorGeometry {
            scroll_top: 11.0,
            ..sample()
        },
        |_| unreachable!()
    ));
    assert_adjustment_at(&mut view, 2);

    capture_interior(&mut view);
    let moved = ScrollAnchorGeometry {
        scroll_top: 12.0,
        viewport_from: len,
        first_viewport_block: ScrollBlock {
            from: len,
            top: 20.0,
        },
        ..sample()
    };
    assert!(view.prepare_scroll_anchor(moved, |height| {
        assert_eq!(height, 21.0);
        // The lookup precedes the viewport, so use its first block at EOF.
        Some(ScrollBlock { from: 2, top: 0.0 })
    }));
    assert_adjustment_at(&mut view, len);

    let invalid = ScrollBlock {
        from: len + 1,
        top: 0.0,
    };
    for bad in [
        ScrollAnchorGeometry {
            viewport_from: invalid.from,
            ..sample()
        },
        ScrollAnchorGeometry {
            first_viewport_block: invalid,
            ..sample()
        },
    ] {
        capture_interior(&mut view);
        assert!(!view.capture_scroll_anchor(bad, |_| unreachable!()));
        assert_no_adjustment(&mut view);
    }
    capture_interior(&mut view);
    assert!(!view.prepare_scroll_anchor(moved, |_| Some(invalid)));
    assert_no_adjustment(&mut view);
}

#[test]
fn only_accepted_composed_changes_map_the_anchor() {
    let text = doc();
    let source = EditorState::new_with_config(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        StateConfig::default().with_candidate_filter(|candidate| {
            let mut plan = candidate.plan().clone();
            if plan
                .annotation(Transaction::user_event_annotation())
                .is_some_and(|e| e == "rewrite")
            {
                let insert = Text::from_lines(&[&[0xdc00, 10], &[]])?;
                plan.changes =
                    ChangeSet::of(candidate.start().text().len(), [Change::new(0..0, insert)])?;
                Ok(CandidateFilterResult::Replace(plan))
            } else {
                Ok(CandidateFilterResult::Keep)
            }
        }),
    )
    .unwrap();
    let step = |state: &EditorState, at: usize, event| {
        let changes = ChangeSet::of(
            state.text().len(),
            [Change::new(at..at, Text::from_units(&[81]).unwrap())],
        )
        .unwrap();
        TransactionStep::apply(
            state
                .prepare_transaction(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&changes)),
                    user_event: event,
                    ..Default::default()
                }])
                .unwrap(),
        )
        .unwrap()
    };
    let mut view = EditorView::new(source.clone());
    capture_interior(&mut view);
    assert_eq!(
        view.update([step(&source, 0, Some("rewrite")), step(&source, 0, None)])
            .unwrap_err(),
        EditError::MismatchedSnapshot
    );
    assert!(view.state().same_snapshot(&source));
    assert_adjustment_at(&mut view, 2);

    capture_interior(&mut view);
    let first = step(&source, 0, Some("rewrite"));
    let second = step(&first.transaction().state, 5, None);
    view.update([first, second]).unwrap().unwrap();
    assert_eq!(
        view.state().text().to_lines(),
        [vec![0xdc00, 10], vec![65, 0xd83d, 81, 0xde00, 66], vec![90]]
    );
    assert_adjustment_at(&mut view, 5);
}

#[test]
fn pending_scroll_and_state_reset_discard_the_old_sample() {
    let source = state();
    let mut view = EditorView::new(source.clone());
    let restore = ScrollSnapshot::capture(
        source.text(),
        ScrollSnapshotGeometry {
            offset: ScrollOffset::default(),
            padding_top: 0.0,
            viewport_from: 0,
            first_viewport_block: sample().first_viewport_block,
        },
        |_| Some(sample().first_viewport_block),
    )
    .unwrap();
    let reveal = [SCROLL_INTO_VIEW.of(ScrollTarget::at(2))];
    let snapshot = [SCROLL_SNAPSHOT.of(restore)];
    for (effects, auto, restore_expected) in [
        (&[][..], true, false),
        (&reveal[..], false, false),
        (&snapshot[..], false, true),
    ] {
        let spec = TransactionSpec {
            effects,
            scroll_into_view: auto,
            ..Default::default()
        };
        capture_interior(&mut view);
        view.dispatch(&[spec]).unwrap();
        let request = view.take_scroll_request().unwrap();
        assert_eq!(
            matches!(request, ScrollRequest::Restore(_)),
            restore_expected
        );
        assert_no_adjustment(&mut view);

        view.dispatch(&[spec]).unwrap();
        assert!(!view.capture_scroll_anchor(sample(), |_| unreachable!()));
        assert!(!view.prepare_scroll_anchor(sample(), |_| unreachable!()));
        assert_eq!(view.take_scroll_request(), Some(request));
    }

    capture_interior(&mut view);
    view.set_state(source);
    assert_no_adjustment(&mut view);

    capture_interior(&mut view);
    let phrase = StateConfig::default()
        .with_phrases(Arc::new(
            [([65].to_vec(), [66].to_vec())].into_iter().collect(),
        ))
        .append();
    let update = view
        .dispatch(&[TransactionSpec {
            effects: &[phrase],
            ..Default::default()
        }])
        .unwrap();
    assert!(update.view_reset());
    assert_no_adjustment(&mut view);

    // Fresh measurement-only geometry can establish a new sample after reset.
    assert!(view.prepare_scroll_anchor(sample(), |_| Some(ScrollBlock { from: 2, top: 20.0 })));
    assert_adjustment_at(&mut view, 2);
}
