//! Length bounds for transaction specs resolved by @codemirror/state 6.7.6.

use std::sync::{Arc, Mutex};

use codemirror_state::{
    Assoc, Change, ChangePermission, ChangeSet, EditError, EditorSelection, EditorState, Extension,
    MapMode, Text, Transaction, TransactionCoordinates, TransactionExtension,
    TransactionFilterResult, change_filter, transaction_extender, transaction_spec_filter,
};
use serde_json::{Value, json};

fn specs(rows: &Value, source: &Text) -> Vec<(TransactionCoordinates, Transaction)> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|spec| {
            let changes = if let Some(wire) = spec.get("wire") {
                ChangeSet::from_json(wire, source).unwrap()
            } else if let Some(edit) = spec.get("edit") {
                let (from, to, insert): (usize, usize, String) =
                    serde_json::from_value(edit.clone()).unwrap();
                ChangeSet::single(Change::new(from..to, insert)).unwrap()
            } else {
                ChangeSet::default()
            };
            let mut tr = Transaction::new(changes);
            if let Some(head) = spec["head"].as_u64() {
                tr = tr.with_selection(EditorSelection::single(head as usize, head as usize));
            }
            let coordinates = if spec["sequential"] == true {
                TransactionCoordinates::Sequential
            } else {
                TransactionCoordinates::Original
            };
            (coordinates, tr)
        })
        .collect()
}

fn scope(tr: &Transaction, length: usize) -> Value {
    let changes = tr.changes();
    json!({
        "length": changes.desc(length).unwrap().length(),
        "mappedEnd": changes.map_pos(length, Assoc::Before),
        "pastEnd": if changes.map_pos_mode(length + 1, Assoc::Before, MapMode::Simple).is_none() {
            "RangeError"
        } else {
            "ok"
        },
    })
}

#[test]
fn resolved_specs_bind_changes_before_hooks_and_on_return() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/transaction_spec_base_length.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let source = row["doc"].as_str().unwrap();
        let length = source.len();
        let events = Arc::new(Mutex::new(Vec::new()));
        let record = |event| {
            let events = events.clone();
            move |tr: &Transaction| {
                events
                    .lock()
                    .unwrap()
                    .push(json!([event, scope(tr, length)]))
            }
        };
        let on_change = record("change");
        let on_extend = record("extend");
        let replacement = row
            .get("replacement")
            .map(|rows| specs(rows, &Text::new(source)));
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([
                change_filter(move |_, tr| {
                    on_change(tr);
                    ChangePermission::Allow
                }),
                transaction_spec_filter(move |_, tr| {
                    Ok(match &replacement {
                        Some(specs) => TransactionFilterResult::Specs(specs.clone()),
                        None => TransactionFilterResult::Transaction(tr),
                    })
                }),
                transaction_extender(move |_, tr| {
                    on_extend(tr);
                    TransactionExtension::default()
                }),
            ]),
        )
        .unwrap();
        let resolved = state
            .resolve_transaction_specs(specs(&row["specs"], state.text()))
            .unwrap();
        let changes = resolved.changes();
        assert_eq!(changes.to_json(source.len()).unwrap(), row["wire"], "{id}");
        let mut peer = Text::new(row["peer"].as_str().unwrap());
        changes.apply_to(&mut peer).unwrap();
        assert_eq!(peer.as_str(), row["peerResult"], "{id}");
        for (part, actual) in [
            ("scope", scope(&resolved, source.len())),
            ("events", json!(*events.lock().unwrap())),
        ] {
            if actual != row[part] {
                mismatches.push(format!("{id}: {part} expected {}, got {actual}", row[part]));
            }
        }
        for (index, wrong) in row["wrong"].as_array().unwrap().iter().enumerate() {
            let wrong = wrong.as_str().unwrap();
            let mut other = EditorState::new(wrong);
            let over = other
                .changes([(0..0, "_")])
                .unwrap()
                .desc(wrong.len())
                .unwrap();
            assert_eq!(row["rebase"][index], "Error", "{id}");
            let mapping = changes.map(&over, false);
            if mapping != Err(EditError::MismatchedLength) {
                mismatches.push(format!(
                    "{id}: wrong-length rebase to {wrong:?}: {mapping:?}"
                ));
            }
            assert_eq!(row["reuse"][index], "RangeError", "{id}");
            let applied = other.update(Transaction::new(changes.clone()));
            if applied != Err(EditError::MismatchedLength) {
                mismatches.push(format!(
                    "{id}: wrong-length update on {wrong:?}: {applied:?}"
                ));
            } else {
                assert_eq!(other.text().as_str(), wrong, "{id}");
            }
        }
        state.apply_resolved(resolved).unwrap();
        assert_eq!(state.text().as_str(), row["result"], "{id}");
        assert_eq!(json!(state.selection().main().head()), row["head"], "{id}");
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn binding_does_not_relax_utf8_or_existing_length_checks() {
    let state = EditorState::with_extensions(
        "a💡\r\nz",
        change_filter(|_, _| panic!("an invalid spec reached the filter")),
    )
    .unwrap();
    let wrong_length = EditorState::new("shorter").changes_from_specs(&[]).unwrap();
    let invalid_range = ChangeSet::single(Change::new(2..5, "")).unwrap();
    let invalid_selection = Transaction::default().with_selection(EditorSelection::single(1, 2));
    for (spec, expected) in [
        (Transaction::new(wrong_length), EditError::MismatchedLength),
        (Transaction::new(invalid_range), EditError::InvalidRange),
        (invalid_selection, EditError::InvalidSelection),
    ] {
        assert_eq!(
            state
                .resolve_transaction_specs([(TransactionCoordinates::Original, spec)])
                .unwrap_err(),
            expected
        );
    }
    assert_eq!(state.text().as_str(), "a💡\r\nz");
}
