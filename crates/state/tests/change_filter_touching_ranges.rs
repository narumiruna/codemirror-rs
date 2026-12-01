//! Replay the change-filter endpoint rules in @codemirror/state 6.7.6.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_state::{
    ChangePermission, EditError, EditorSelection, EditorState, Extension, Text, Transaction,
    change_filter, transaction_filter,
};
use serde_json::{Value, json};

#[test]
fn touching_protected_ranges_match_the_pin() {
    for line in include_str!("fixtures/change_filter_touching_ranges.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let source = Text::new(row["source"].as_str().unwrap());
        let extensions = Extension::group(row["lists"].as_array().unwrap().iter().map(|list| {
            let permission = if list == &json!(true) {
                ChangePermission::Allow
            } else {
                let bounds: Vec<usize> = serde_json::from_value(list.clone()).unwrap();
                let (pairs, remainder) = bounds.as_chunks::<2>();
                assert!(remainder.is_empty(), "{id}");
                ChangePermission::Protect(pairs.iter().map(|&[from, to]| from..to).collect())
            };
            change_filter(move |_, _| permission.clone())
        }));
        let mut state = EditorState::create_from_text(source.clone(), None, extensions).unwrap();
        let edits: Vec<(usize, String)> = serde_json::from_value(row["edits"].clone()).unwrap();
        let changes = state
            .changes(edits.iter().map(|(at, insert)| (*at..*at, insert)))
            .unwrap();
        let selection = EditorSelection::from_json(&row["selection"]).unwrap();
        let resolved = state
            .filter_transaction(
                Transaction::new(changes)
                    .with_selection(selection)
                    .with_scroll_into_view(),
            )
            .unwrap();
        assert_eq!(json!(resolved.scroll_into_view()), row["scroll"], "{id}");
        assert_eq!(
            state.text(),
            &source,
            "{id}: resolution must not edit the state"
        );
        let applied = state.apply_resolved(resolved).unwrap().unwrap();
        assert_eq!(json!(state.text().as_str()), row["result"], "{id}");
        let accepted: Vec<_> = applied
            .forward
            .changes()
            .map(|(range, insert)| (range.start, range.end, insert))
            .collect();
        assert_eq!(json!(accepted), row["accepted"], "{id}");
        assert_eq!(state.selection().to_json(), row["newSelection"], "{id}");

        let mut reverted = state.text().clone();
        applied.inverse.apply_to(&mut reverted).unwrap();
        assert_eq!(reverted, source, "{id}");
    }
}

#[test]
fn invalid_protection_endpoint_rejects_atomically_even_inside_another_range() {
    let later_calls = Arc::new(AtomicUsize::new(0));
    let counter = later_calls.clone();
    let extensions = Extension::group([
        change_filter(|_, _| ChangePermission::Protect(std::iter::once(1..5).collect())),
        change_filter(|_, _| ChangePermission::Protect(std::iter::once(2..5).collect())),
        transaction_filter(move |_, tr| {
            counter.fetch_add(1, Ordering::Relaxed);
            Ok(tr)
        }),
    ]);
    let source = Text::new("a💡bc\r\nz");
    let selection = EditorSelection::single(9, 7);
    let mut state =
        EditorState::create_from_text(source.clone(), Some(selection.clone()), extensions).unwrap();
    let tr = Transaction::new(state.changes([(0..1, "X"), (9..10, "Y")]).unwrap())
        .with_selection(EditorSelection::single(1, 1));
    assert_eq!(state.update(tr), Err(EditError::InvalidRange));
    assert_eq!(state.text(), &source);
    assert_eq!(state.selection(), &selection);
    assert_eq!(later_calls.load(Ordering::Relaxed), 0);
}
