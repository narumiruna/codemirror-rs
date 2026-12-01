use std::ops::Range;

use codemirror_rs::{
    Change, ChangeSet, EditError, EditorState, Text, Transaction,
    merge::{
        MergeView, MergeViewConfig, Side, UnifiedMergeConfig, accept_chunk, get_chunks,
        get_original_doc, merge_change_paint, original_doc_change_effect, reject_chunk,
        unified_merge_view,
    },
};
use serde_json::{Value, json};

fn unified(a: &str, b: &str) -> EditorState {
    EditorState::with_extensions(b, unified_merge_view(UnifiedMergeConfig::new(Text::new(a))))
        .unwrap()
}

fn coords(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

#[test]
fn stock_changed_line_paint_matches_the_pinned_browser() {
    for line in include_str!("fixtures/merge_change_paint_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let a = row["a"].as_str().unwrap();
        let b = row["b"].as_str().unwrap();
        let pair = MergeView::new(
            EditorState::new(a),
            EditorState::new(b),
            MergeViewConfig::default(),
        )
        .unwrap();
        let unified = unified(a, b);
        let states = [pair.state(Side::A), pair.state(Side::B), &unified];
        for (i, state) in states.into_iter().enumerate() {
            let viewport = &row["viewports"][i];
            let number = |index: usize| usize::try_from(viewport[index].as_u64().unwrap()).unwrap();
            let paint = merge_change_paint(
                state,
                number(0)..number(1),
                row["highlightChanges"].as_bool().unwrap(),
            )
            .unwrap()
            .unwrap();
            let side = if paint.side == Side::A { "a" } else { "b" };
            let actual = json!({
                "side": side,
                "blocks": paint.blocks.into_iter().map(coords).collect::<Vec<_>>(),
                "lines": paint.lines,
                "text": paint.text.into_iter().map(coords).collect::<Vec<_>>(),
            });
            assert_eq!(actual, row["plans"][i], "{} {i}", row["name"]);
        }
    }
}

#[test]
fn terminal_line_paint_after_edits_preserves_exact_chunk_actions() {
    let initial = ["start\r\nold 🍎", "start\r\nnew 🍋"];
    let sides = [Side::A, Side::B];
    for (index, side) in sides.into_iter().enumerate() {
        let mut pair = MergeView::new(
            EditorState::new(initial[0]),
            EditorState::new(initial[1]),
            MergeViewConfig::default(),
        )
        .unwrap();
        let mut unified = unified(initial[0], initial[1]);
        let mut expected = initial.map(str::to_owned);
        let end = expected[index].len();
        expected[index].push_str("\r\n");
        let changes = ChangeSet::single(Change::new(end..end, "\r\n")).unwrap();
        pair.dispatch(side, Transaction::new(changes.clone()))
            .unwrap();
        let edit = if side == Side::A {
            Transaction::default()
                .with_effects([original_doc_change_effect(&unified, changes).unwrap()])
        } else {
            Transaction::new(changes)
        };
        unified.update(edit).unwrap();

        let [a, b] = expected.each_ref().map(String::as_str);
        assert_eq!(get_original_doc(&unified).unwrap().unwrap().as_str(), a);
        assert_eq!(unified.text().as_str(), b);
        for (i, pane) in sides.map(|side| pair.state(side)).into_iter().enumerate() {
            assert_eq!(pane.text().as_str(), expected[i]);
            let paint = merge_change_paint(pane, 7..8, true).unwrap().unwrap();
            if i == index {
                assert_eq!(paint.lines, [7, end + 2]);
            } else {
                assert_eq!(paint.lines, [7]);
            }
        }
        let paint = merge_change_paint(&unified, 7..8, true).unwrap().unwrap();
        assert_eq!(
            paint.lines,
            if side == Side::B {
                vec![7, end + 2]
            } else {
                vec![7]
            }
        );

        for (destination, doc, action) in [
            (Side::A, b, accept_chunk(&unified, Some(b.len()))),
            (Side::B, a, reject_chunk(&unified, Some(b.len()))),
        ] {
            let mut pair = pair.clone();
            pair.reconfigure(MergeViewConfig {
                revert_to: Some(destination),
                ..pair.config()
            });
            assert!(pair.revert(0).unwrap());
            assert!(pair.chunks().is_empty());
            assert_eq!(sides.map(|side| pair.state(side).text().as_str()), [doc; 2]);

            let mut state = unified.clone();
            state.update(action.unwrap().unwrap()).unwrap();
            assert!(get_chunks(&state).unwrap().unwrap().0.is_empty());
            assert_eq!(get_original_doc(&state).unwrap().unwrap().as_str(), doc);
            assert_eq!(state.text().as_str(), doc);
        }
    }
}

#[test]
fn viewport_selects_whole_intersecting_chunks_and_checks_byte_bounds() {
    let state = unified(
        "start\nold 🦀\n\nold again\nkeep",
        "start\nnew 🍎\n\nnew again\nkeep",
    );
    let paint = merge_change_paint(&state, 15..16, true).unwrap().unwrap();
    assert_eq!(paint.lines, [6, 15, 16]);
    assert_eq!(paint.blocks.as_slice(), std::slice::from_ref(&(6..26)));
    assert_eq!(paint.text, [6..14, 16..19]);
    for viewport in [0..6, 26..30] {
        assert!(
            merge_change_paint(&state, viewport, true)
                .unwrap()
                .unwrap()
                .lines
                .is_empty()
        );
    }
    assert_eq!(
        merge_change_paint(&state, 12..16, true),
        Err(EditError::InvalidRange)
    );
    assert!(
        merge_change_paint(&EditorState::new("keep"), 0..4, true)
            .unwrap()
            .is_none()
    );
}
