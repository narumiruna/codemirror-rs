//! Replay effect mapping through the full ChangeSet rebase in @codemirror/state 6.7.6.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_state::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, Change, ChangeSet, EditError, EditorSelection, EditorState,
    MapMode, RangeEdit, SelectionRange, StateEffectType, Text, Transaction, TransactionCoordinates,
};
use serde_json::{Value, json};

#[test]
fn change_by_range_rebases_the_later_effects_like_the_pin() {
    replay("byRange", |state, first, second, later_end| {
        state.change_by_range(|at| {
            let (transaction, cursor) = if at.head() == 0 {
                (&first, 0)
            } else {
                (&second, later_end)
            };
            Ok(RangeEdit {
                changes: transaction.changes().clone(),
                selection: SelectionRange::new(cursor, cursor),
                effects: transaction.effects().to_vec(),
            })
        })
    });
}

#[test]
fn original_specs_rebase_the_later_effects_like_the_pin() {
    replay("merged", |state, first, second, later_end| {
        state.resolve_transaction_specs([
            (TransactionCoordinates::Original, first),
            (
                TransactionCoordinates::Original,
                second.with_selection(EditorSelection::single(later_end, later_end)),
            ),
        ])
    });
}

fn replay(
    output: &str,
    resolve: impl Fn(&EditorState, Transaction, Transaction, usize) -> Result<Transaction, EditError>,
) {
    let tracked = StateEffectType::with_mapping(|(id, at): &(String, usize), changes| {
        Some((
            id.clone(),
            changes.map_pos(*at, Assoc::Before, MapMode::TrackDel)?,
        ))
    });
    for line in include_str!("fixtures/change_set_rebase_geometry.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let source = Text::new(row["source"].as_str().unwrap());
        let mut state =
            EditorState::with_extensions(source.as_str(), ALLOW_MULTIPLE_SELECTIONS.of(true))
                .unwrap();
        let original = two_cursors(source.len());
        state
            .update(Transaction::default().with_selection(original.clone()))
            .unwrap();
        let first = Transaction::new(ChangeSet::from_json(&row["first"], &source).unwrap())
            .with_effects([tracked.of(("first".to_owned(), 0))]);
        let effects: Vec<(String, usize)> =
            serde_json::from_value(row["laterEffects"].clone()).unwrap();
        let second = Transaction::new(ChangeSet::from_json(&row["second"], &source).unwrap())
            .with_effects(effects.into_iter().map(|value| tracked.of(value)));
        let later_end = serde_json::from_value(row["laterEnd"].clone()).unwrap();
        let resolved = resolve(&state, first, second, later_end).unwrap();
        let expected = &row[output];
        assert_eq!(state.text(), &source, "{id}: resolution must not edit text");
        assert_eq!(
            state.selection(),
            &original,
            "{id}: resolution must not move the selection"
        );
        assert_eq!(
            resolved.changes().to_json(source.len()).unwrap(),
            expected["wire"],
            "{id}: rebasing the effects must not rewrite accepted sections"
        );
        let effects: Vec<_> = resolved
            .effects()
            .iter()
            .map(|effect| effect.get(&tracked).unwrap())
            .collect();
        assert_eq!(json!(effects), expected["effects"], "{id}");
        let applied = state.apply_resolved(resolved).unwrap().unwrap();
        assert_eq!(json!(state.text().as_str()), expected["result"], "{id}");
        assert_eq!(state.selection().to_json(), expected["selection"], "{id}");
        let mut reverted = state.text().clone();
        applied.inverse.apply_to(&mut reverted).unwrap();
        assert_eq!(reverted, source, "{id}");
    }
}

fn two_cursors(end: usize) -> EditorSelection {
    EditorSelection::new(
        vec![SelectionRange::new(0, 0), SelectionRange::new(end, end)],
        1,
    )
    .unwrap()
}

#[test]
fn a_split_scalar_in_the_later_edit_is_rejected_before_mapping_effects() {
    let source = "a💡bc\r\nz";
    let original = two_cursors(source.len());
    let mut state =
        EditorState::with_extensions(source, ALLOW_MULTIPLE_SELECTIONS.of(true)).unwrap();
    state
        .update(Transaction::default().with_selection(original.clone()))
        .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let observed = StateEffectType::with_mapping(move |_: &(), _| {
        counter.fetch_add(1, Ordering::Relaxed);
        Some(())
    });
    let first = ChangeSet::from_json(&json!([1, [4], [1], 4]), state.text()).unwrap();
    let invalid = ChangeSet::single(Change::new(2..5, "")).unwrap();
    let result = state.change_by_range(|at| {
        Ok(RangeEdit {
            changes: if at.head() == 0 {
                first.clone()
            } else {
                invalid.clone()
            },
            selection: SelectionRange::new(0, 0),
            effects: vec![observed.of(())],
        })
    });
    assert!(matches!(result, Err(EditError::InvalidRange)));
    let result = state.resolve_transaction_specs([
        (
            TransactionCoordinates::Original,
            Transaction::new(first).with_effects([observed.of(())]),
        ),
        (TransactionCoordinates::Original, Transaction::new(invalid)),
    ]);
    assert!(matches!(result, Err(EditError::InvalidRange)));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(state.text().as_str(), source);
    assert_eq!(state.selection(), &original);
}
