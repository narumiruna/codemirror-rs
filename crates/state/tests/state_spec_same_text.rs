//! Accepted, identical replacements in @codemirror/state 6.7.6 transaction specs.

use codemirror_state::{
    ChangePermission, EditorSelection, EditorState, Extension, StateField, Transaction,
    TransactionCoordinates::Original, TransactionFilterResult, change_filter,
    transaction_spec_filter,
};
use serde_json::{Value, json};

#[test]
fn identical_replacement_maps_the_caret_and_updates_fields() {
    replay("identical");
}

#[test]
fn identical_replacement_stays_in_a_mixed_transaction() {
    replay("mixed");
}

#[test]
fn replacement_specs_from_a_filter_also_keep_their_geometry() {
    replay("filter-replacement");
}

#[test]
fn a_change_filter_can_still_reject_the_replacement() {
    replay("rejected");
}

#[test]
fn merging_a_resolved_spec_into_a_raw_transaction_keeps_the_replacement() {
    let row = fixture("identical");
    let mut state = EditorState::new(row["doc"].as_str().unwrap());
    let head = position(&row["head"]);
    state
        .set_selection(EditorSelection::single(head, head))
        .unwrap();
    let tr = state
        .resolve_transaction_specs([(Original, spec(&state, &row["replacement"]))])
        .unwrap();
    let combined = Transaction::default()
        .merge(tr, state.text().len(), Original)
        .unwrap();
    assert!(state.apply_resolved(combined).unwrap().is_some());
    assert_eq!(state.selection().main().head(), position(&row["nextHead"]));
}

#[test]
fn raw_transactions_still_discard_identical_replacements_by_default() {
    let row = fixture("identical");
    let mut state = EditorState::new(row["doc"].as_str().unwrap());
    let head = position(&row["head"]);
    state
        .set_selection(EditorSelection::single(head, head))
        .unwrap();
    assert!(
        state
            .apply(spec(&state, &row["replacement"]))
            .unwrap()
            .is_none()
    );
    assert_eq!(state.selection().main().head(), head);
}

fn replay(id: &str) {
    let row = fixture(id);
    let field = StateField::new(
        |_| Ok(0),
        |count, update| Ok(count + usize::from(!update.changes().is_empty())),
    );
    let hook = match id {
        "filter-replacement" => {
            let input = row["replacement"].clone();
            transaction_spec_filter(move |state, _| {
                Ok(TransactionFilterResult::Specs(vec![
                    (Original, spec(state, &input)),
                    (Original, Transaction::default()),
                ]))
            })
        }
        "rejected" => change_filter(|_, _| ChangePermission::Reject),
        _ => Extension::default(),
    };
    let head = position(&row["head"]);
    let mut state = EditorState::create(
        row["doc"].as_str().unwrap(),
        Some(EditorSelection::single(head, head)),
        Extension::group([field.extension(), hook]),
    )
    .unwrap();
    let before = state.text().clone();
    let tr = state
        .resolve_transaction_specs(
            row["specs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|input| (Original, spec(&state, input))),
        )
        .unwrap();
    assert_eq!(
        tr.changes().to_utf16_json(&before).unwrap(),
        row["changes"],
        "{id} resolved geometry"
    );
    assert_eq!(
        tr.annotations().len(),
        1,
        "{id} time is the only annotation"
    );

    let edit = state.apply_resolved(tr).unwrap();
    assert_eq!(
        json!(state.selection().main().head()),
        row["nextHead"],
        "{id} caret"
    );
    assert_eq!(json!(state.text().as_str()), row["next"], "{id} document");
    assert_eq!(
        json!(*state.context().field(&field).unwrap().unwrap()),
        row["changedCount"],
        "{id} field update"
    );
    assert_eq!(
        json!(edit.is_some()),
        row["docChanged"],
        "{id} accepted edit"
    );
    if let Some(edit) = edit {
        assert_eq!(
            edit.forward.to_utf16_json(&before).unwrap(),
            row["changes"],
            "{id} accepted geometry"
        );
        let mut restored = state.text().clone();
        edit.inverse.apply_to(&mut restored).unwrap();
        assert_eq!(restored, before);
    }
}

fn fixture(id: &str) -> Value {
    include_str!("fixtures/state_spec_same_text.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["id"] == id)
        .expect("pinned transaction spec case")
}

fn spec(state: &EditorState, input: &Value) -> Transaction {
    let range = position(&input[0])..position(&input[1]);
    Transaction::new(
        state
            .changes([(range, input[2].as_str().unwrap())])
            .unwrap(),
    )
}

fn position(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}
