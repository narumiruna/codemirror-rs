//! Check when later sequential specs map their effects.

use std::sync::{Arc, Mutex};

use codemirror_state::{
    Assoc, Change, ChangeSet, EditorSelection, EditorState, MapMode, StateEffectType, Transaction,
    TransactionCoordinates::Sequential,
};
use serde_json::json;

fn edit(from: usize, to: usize, insert: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap())
}

#[test]
fn length_preserving_sequential_specs_map_later_effects_in_pinned_order() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let position = StateEffectType::with_mapping({
        let events = events.clone();
        move |&(name, pos, passes): &(&str, usize, usize), mapping| {
            let mapped = mapping.map_pos(pos, Assoc::Before, MapMode::Simple)?;
            events.lock().unwrap().push(json!([
                name,
                mapping.is_empty(),
                mapping.length(),
                mapping.new_length(),
                mapped,
            ]));
            (!(name == "drop" && mapping.is_empty())).then_some((name, mapped, passes + 1))
        }
    });
    let mut state = EditorState::new("😀bc");
    let transaction = state
        .resolve_transaction_specs([
            (
                Sequential,
                edit(0, 0, "⭐").with_effects([position.of(("first", 8, 0))]),
            ),
            (
                Sequential,
                edit(7, 8, "B")
                    .with_selection(EditorSelection::single(9, 9))
                    .with_effects([position.of(("second", 7, 0)), position.of(("drop", 7, 0))]),
            ),
            (
                Sequential,
                Transaction::default().with_effects([position.of(("last", 9, 0))]),
            ),
        ])
        .unwrap();
    let effects: Vec<_> = transaction
        .effects()
        .iter()
        .map(|effect| *effect.get(&position).unwrap())
        .collect();
    state.apply_resolved(transaction).unwrap();
    assert_eq!(
        json!({"events": *events.lock().unwrap(), "effects": effects,
            "doc": state.text().as_str(), "head": state.selection().main().head()}),
        serde_json::from_str::<serde_json::Value>(include_str!(
            "fixtures/transaction_sequential_effect_mapping.jsonl"
        ))
        .unwrap()
    );
}

#[test]
fn later_sequential_effects_can_map_the_end_of_new_utf8_text() {
    let position = StateEffectType::with_mapping(|&(pos, passes), mapping| {
        assert!(mapping.is_empty());
        assert_eq!(mapping.length(), 8);
        Some((
            mapping.map_pos(pos, Assoc::Before, MapMode::Simple)?,
            passes + 1,
        ))
    });
    let mut state = EditorState::new("é");
    let transaction = state
        .resolve_transaction_specs([
            (Sequential, edit(2, 2, "xy")),
            (
                Sequential,
                edit(4, 4, "😀")
                    .with_selection(EditorSelection::single(8, 8))
                    .with_effects([position.of((8, 0))]),
            ),
        ])
        .unwrap();
    assert_eq!(transaction.effects()[0].get(&position), Some(&(8, 1)));
    state.apply_resolved(transaction).unwrap();
    assert_eq!(state.text().as_str(), "éxy😀");
    assert_eq!(state.selection().main().head(), 8);
}
