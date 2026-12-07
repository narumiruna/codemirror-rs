use codemirror_search::utf16::{
    self as search, QueryCommandResult, SearchConfig, SearchOptions, SearchPanelField,
    SearchPanelInput, SearchQuery, StockSearchPanel,
};
use codemirror_state::utf16::{
    EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
};
use codemirror_view::view::utf16::{
    ANNOUNCE, EditorView, SCROLL_INTO_VIEW, ScrollStrategy, ScrollTarget,
};
use std::sync::{Arc, Mutex};

#[test]
fn mounted_default_reveals_the_match_instead_of_only_its_head() {
    let doc = [97, 98, 99];
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(0, 0),
        Extension::default(),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let plan = search::find_next(&view, &doc, false).unwrap().unwrap();
    assert!(!plan.transaction.scroll_into_view);
    view.dispatch(&[plan.transaction.as_spec()]).unwrap();
    let target = view.take_scroll_target().unwrap();
    assert_eq!(
        (target.range.from(), target.range.to(), target.y),
        (0, 3, ScrollStrategy::Nearest)
    );
}

#[test]
fn panel_enter_uses_its_view_and_reveals_the_mapped_range_after_announcements() {
    for regexp in [false, true] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let sink = calls.clone();
        let doc: Vec<_> = "one one".encode_utf16().collect();
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Units(&doc),
                EditorSelection::single(0, 0),
                Extension::group([
                    search::extension(SearchConfig::default()),
                    search::scroll_to_match(move |range, request| {
                        let view = request.view().unwrap();
                        assert!(!view.focused(), "the form, not the editor, has focus");
                        assert!(view.state().same_snapshot(request.state()));
                        sink.lock().unwrap().push((
                            view.state().text().len(),
                            range.from(),
                            range.to(),
                        ));
                        SCROLL_INTO_VIEW.of(ScrollTarget {
                            y: ScrollStrategy::End,
                            ..ScrollTarget::new(range)
                        })
                    }),
                ]),
            )
            .unwrap(),
        );
        let open = search::open_search_panel(view.state(), SearchPanelInput::Missing)
            .unwrap()
            .unwrap();
        view.dispatch(&[open.as_spec()]).unwrap();
        let q = SearchQuery::from_input(
            &doc[..3],
            SearchOptions {
                regexp,
                ..Default::default()
            },
        )
        .with_replacement(&[120]);
        view.dispatch(&[TransactionSpec {
            effects: &[search::set_search_query(q)],
            ..Default::default()
        }])
        .unwrap();
        for (field, shift, expected, notices) in [
            (SearchPanelField::Search, false, 0..3, 1),
            (SearchPanelField::Replacement, false, 2..5, 2),
            (SearchPanelField::Search, true, 2..5, 1),
        ] {
            let form = search::get_search_panel::<StockSearchPanel>(&view)
                .unwrap()
                .form();
            let Some(QueryCommandResult::Update(plan)) = form.enter(&view, field, shift).unwrap()
            else {
                panic!("expected navigation")
            };
            let update = view.dispatch(&[plan.transaction.as_spec()]).unwrap();
            let tx = update.transactions()[0].transaction();
            assert!(!tx.scroll_into_view);
            let (last, first) = tx.effects.split_last().unwrap();
            assert_eq!(first.len(), notices);
            assert!(first.iter().all(|e| e.get(&ANNOUNCE).is_some()));
            let target = view.take_scroll_target().unwrap();
            assert_eq!(last.get(&SCROLL_INTO_VIEW), Some(&target));
            assert_eq!(target.y, ScrollStrategy::End);
            assert_eq!(target.range.from()..target.range.to(), expected);
        }
        assert_eq!(*calls.lock().unwrap(), [(7, 0, 3), (7, 2, 5), (5, 2, 5)]);
    }
}
