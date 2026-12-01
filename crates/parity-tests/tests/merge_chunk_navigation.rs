use codemirror_rs::{
    EditorSelection, EditorState, Extension, SelectionRange, Text, Transaction,
    merge::{
        MergeView, MergeViewConfig, Side, UnifiedMergeConfig, go_to_next_chunk,
        go_to_previous_chunk, unified_merge_view,
    },
    view::{CURSOR_SCROLL_MARGIN, CursorScrollMargin, EditorView, SCROLL_INTO_VIEW, ScrollTarget},
};
use serde_json::Value;

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn chunk_navigation_reveals_the_whole_destination_in_the_pinned_order() {
    for line in include_str!("fixtures/merge_chunk_navigation.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let extensions = Extension::group([
            unified_merge_view(UnifiedMergeConfig::new(Text::new(
                row["a"].as_str().unwrap(),
            ))),
            CURSOR_SCROLL_MARGIN.of(CursorScrollMargin::uniform(17.0)),
        ]);
        let mut state =
            EditorState::with_extensions(row["b"].as_str().unwrap(), extensions).unwrap();
        state
            .update(
                Transaction::default().with_selection(EditorSelection::single(
                    number(&row["start"][0]),
                    number(&row["start"][1]),
                )),
            )
            .unwrap();
        let tx = match row["direction"].as_str().unwrap() {
            "next" => go_to_next_chunk(&state),
            "previous" => go_to_previous_chunk(&state),
            _ => unreachable!(),
        }
        .unwrap();
        let result = &row["result"];
        if result.is_null() {
            assert!(tx.is_none(), "{line}");
            continue;
        }
        let tx = tx.unwrap_or_else(|| panic!("expected navigation: {line}"));
        let position = number(&result["position"]);
        let target = ScrollTarget::new(SelectionRange::new(
            number(&result["target"][0]),
            number(&result["target"][1]),
        ));
        assert_eq!(result["x"], "nearest");
        assert_eq!(result["y"], "nearest");
        assert_eq!(Some(target.x_margin), result["xMargin"].as_f64());
        assert_eq!(Some(target.y_margin), result["yMargin"].as_f64());
        assert_eq!(tx.effects().len(), 1, "{line}");
        assert_eq!(
            tx.effects()[0].get(&SCROLL_INTO_VIEW),
            Some(&target),
            "{line}"
        );
        assert_eq!(tx.user_event(), result["event"].as_str(), "{line}");
        assert!(!tx.scroll_into_view() && tx.changes().is_empty(), "{line}");
        let mut view = EditorView::<()>::new(state);
        view.update(tx, (), |_| (None, ())).unwrap();
        assert_eq!(
            view.state().selection().main(),
            SelectionRange::new(position, position),
            "{line}"
        );
        assert_eq!(view.take_scroll_target(), Some(target), "{line}");
    }
}

#[test]
fn side_by_side_navigation_uses_the_active_side_byte_ranges() {
    let view = MergeView::new(
        EditorState::new("same\r\nold 😀\r\nend"),
        EditorState::new("same\r\nnew words\r\nend"),
        MergeViewConfig::default(),
    )
    .unwrap();
    for (side, end) in [(Side::A, 16), (Side::B, 17)] {
        let tx = go_to_next_chunk(view.state(side)).unwrap().unwrap();
        assert_eq!(
            tx.effects()[0].get(&SCROLL_INTO_VIEW),
            Some(&ScrollTarget::new(SelectionRange::new(end, 6)))
        );
    }
}
