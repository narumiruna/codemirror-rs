//! Replay protected change-set lengths from @codemirror/state 6.7.6.

use std::sync::{Arc, Mutex};

use codemirror_state::{
    Assoc, Change, ChangePermission, ChangeSet, EditError, EditorSelection, EditorState, Extension,
    MapMode, Transaction, TransactionExtension, change_filter, transaction_extender,
    transaction_filter,
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/change_filter_protected_length.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn resolve(row: &Value, bound: bool, observer: Extension) -> (EditorState, Transaction) {
    let protection: Vec<usize> = serde_json::from_value(row["protection"].clone()).unwrap();
    let (pairs, remainder) = protection.as_chunks::<2>();
    assert!(remainder.is_empty());
    let permission = ChangePermission::Protect(pairs.iter().map(|&[from, to]| from..to).collect());
    let filter = change_filter(move |_, _| permission.clone());
    let source = row["source"].as_str().unwrap();
    let state = EditorState::with_extensions(source, Extension::group([filter, observer])).unwrap();
    let edit: Option<(usize, usize, String)> = serde_json::from_value(row["edit"].clone()).unwrap();
    let edits = edit.map(|(from, to, insert)| (from..to, insert));
    let changes = if bound {
        state.changes(edits)
    } else {
        ChangeSet::new(
            edits
                .map(|(range, insert)| Change::new(range, insert))
                .into_iter()
                .collect(),
        )
    }
    .unwrap();
    let head = serde_json::from_value(row["proposedHead"].clone()).unwrap();
    let resolved = state
        .filter_transaction(
            Transaction::new(changes).with_selection(EditorSelection::single(head, head)),
        )
        .unwrap();
    (state, resolved)
}

#[test]
fn protected_changes_keep_the_pin_geometry_and_selection() {
    for row in rows() {
        for bound in [false, true] {
            let (mut state, resolved) = resolve(&row, bound, Extension::default());
            assert_eq!(state.text().as_str(), row["source"], "{}", row["id"]);
            let changes = resolved.changes();
            assert_eq!(
                changes.to_utf16_json(state.text()).unwrap(),
                row["wire"],
                "{}",
                row["id"]
            );
            let mut peer = EditorState::new(row["peer"].as_str().unwrap());
            peer.apply_resolved(Transaction::new(changes.clone()))
                .unwrap();
            assert_eq!(peer.text().as_str(), row["peerResult"], "{}", row["id"]);
            state.apply_resolved(resolved).unwrap();
            assert_eq!(state.text().as_str(), row["result"], "{}", row["id"]);
            assert_eq!(
                json!(state.selection().main().head()),
                row["selection"],
                "{}",
                row["id"]
            );
        }
    }
}

#[test]
fn protected_changes_reject_reuse_at_another_document_length() {
    let mut differences = Vec::new();
    for row in rows() {
        for bound in [false, true] {
            let (_, resolved) = resolve(&row, bound, Extension::default());
            for (wrong, error) in row["wrong"]
                .as_array()
                .unwrap()
                .iter()
                .zip(row["rejection"].as_array().unwrap())
            {
                assert_eq!(error, "RangeError");
                let source = wrong.as_str().unwrap();
                let mut other = EditorState::new(source);
                let result = other.apply_resolved(Transaction::new(resolved.changes().clone()));
                if !matches!(result, Err(EditError::MismatchedLength))
                    || other.text().as_str() != source
                {
                    differences.push(format!(
                        "{} (bound input: {bound}) on {source:?}: {result:?}, text {:?}",
                        row["id"],
                        other.text().as_str()
                    ));
                }
            }
        }
    }
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));
}

#[test]
fn filters_and_extenders_observe_the_bound_protection_result() {
    type Log = Arc<Mutex<Vec<Value>>>;
    let observe = |events: &Log, phase, state: &EditorState, tr: &Transaction| {
        let changes = tr.changes();
        let past_end = changes.map_pos_mode(state.text().len() + 1, Assoc::Before, MapMode::Simple);
        let error = past_end.is_none().then_some("RangeError");
        events.lock().unwrap().push(json!([
            phase,
            changes.to_utf16_json(state.text()).unwrap(),
            error
        ]));
    };
    let mut differences = Vec::new();
    for row in rows() {
        for bound in [false, true] {
            let events = Log::default();
            let filter_events = events.clone();
            let extender_events = events.clone();
            let observer = Extension::group([
                transaction_filter(move |state, tr| {
                    observe(&filter_events, "filter", state, &tr);
                    Ok(tr)
                }),
                transaction_extender(move |state, tr| {
                    observe(&extender_events, "extender", state, tr);
                    TransactionExtension::default()
                }),
            ]);
            resolve(&row, bound, observer);
            let actual = json!(*events.lock().unwrap());
            if actual != row["observations"] {
                differences.push(format!("{} (bound input: {bound}): {actual}", row["id"]));
            }
        }
    }
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));
}

#[test]
fn allow_and_filter_bypass_keep_raw_changes_unbound() {
    for (permission, bypass) in [
        (ChangePermission::Allow, false),
        (ChangePermission::Protect(Vec::new()), true),
    ] {
        let state =
            EditorState::with_extensions("aé", change_filter(move |_, _| permission.clone()))
                .unwrap();
        let raw = ChangeSet::single(Change::new(1..1, "!")).unwrap();
        let tr = Transaction::new(raw.clone());
        let tr = if bypass { tr.without_filtering() } else { tr };
        assert_eq!(state.filter_transaction(tr).unwrap().changes(), &raw);
    }
}
