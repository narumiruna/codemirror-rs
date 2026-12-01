//! Replay the length bound on changes rejected by @codemirror/state 6.7.6.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_state::{
    Assoc, Change, ChangePermission, ChangeSet, ChangeSpec, EditError, EditorSelection,
    EditorState, MapMode, StateEffectType, Transaction, change_filter,
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/change_filter_rejected_length.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn resolve(row: &Value, bound: bool) -> (EditorState, Transaction, Vec<usize>) {
    let source = row["source"].as_str().unwrap();
    let state =
        EditorState::with_extensions(source, change_filter(|_, _| ChangePermission::Reject))
            .unwrap();
    let edit: Option<(usize, usize, String)> = serde_json::from_value(row["edit"].clone()).unwrap();
    let edits = edit.iter().map(|(from, to, text)| (*from..*to, text));
    let changes = if bound {
        state.changes(edits)
    } else {
        ChangeSet::new(
            edits
                .map(|(range, text)| Change::new(range, text))
                .collect(),
        )
    }
    .unwrap();
    let marker = StateEffectType::with_mapping(|&at, desc| {
        desc.map_pos(at, Assoc::Before, MapMode::TrackDel)
    });
    let marks: Vec<usize> = serde_json::from_value(row["marks"].clone()).unwrap();
    let head = row["head"].as_u64().unwrap() as usize;
    let result = state
        .filter_transaction(
            Transaction::new(changes)
                .with_selection(EditorSelection::single(head, head))
                .with_effects(marks.into_iter().map(|at| marker.of(at))),
        )
        .unwrap();
    let effects = result
        .effects()
        .iter()
        .map(|effect| *effect.get(&marker).unwrap())
        .collect();
    (state, result, effects)
}

#[test]
fn rejection_restores_original_text_and_maps_metadata() {
    for row in rows() {
        for bound in [true, false] {
            let (mut state, result, effects) = resolve(&row, bound);
            let id = &row["name"];
            let changes = result.changes();
            let len = state.text().len();
            assert_eq!(changes.to_json(len).unwrap(), row["wire"], "{id}");
            assert_eq!(json!(changes.is_empty()), row["empty"], "{id}");
            assert_eq!(
                json!(changes.map_pos(len, Assoc::Before)),
                row["end"],
                "{id}"
            );
            assert_eq!(json!(effects), row["effects"], "{id}");
            assert!(state.apply_resolved(result).unwrap().is_none(), "{id}");
            assert_eq!(state.text().as_str(), row["result"], "{id}");
            assert_eq!(
                json!(state.selection().main().head()),
                row["selection"],
                "{id}"
            );
        }
    }
}

#[test]
fn rejected_changes_still_require_the_original_length() {
    for row in rows() {
        for bound in [true, false] {
            let (state, result, _) = resolve(&row, bound);
            let id = &row["name"];
            let changes = result.changes();
            assert_eq!(row["sameLength"], Value::Null, "{id}");
            let peer = row["peer"].as_str().unwrap();
            let mut same = EditorState::new(peer);
            same.update(Transaction::new(changes.clone())).unwrap();
            assert_eq!(same.text().as_str(), peer, "{id}");
            let wrong = row["wrong"].as_array().unwrap();
            let errors = row["wrongLength"].as_array().unwrap();
            for (wrong, error) in wrong.iter().zip(errors) {
                assert_eq!(error, "RangeError", "{id}");
                let wrong = wrong.as_str().unwrap();
                let mut other = EditorState::new(wrong);
                assert_eq!(
                    other.update(Transaction::new(changes.clone())),
                    Err(EditError::MismatchedLength),
                    "{id}: dispatch to a different length (bound input: {bound})"
                );
                assert_eq!(
                    other.changes_from_specs(&[ChangeSpec::Set(changes)]),
                    Err(EditError::MismatchedLength),
                    "{id}"
                );
                assert_eq!(other.text().as_str(), wrong, "{id}");
            }
            assert_eq!(row["pastEnd"], "RangeError", "{id}");
            assert_eq!(
                changes.map_pos_mode(state.text().len() + 1, Assoc::Before, MapMode::Simple),
                None,
                "{id}: scope length (bound input: {bound})"
            );
        }
    }
}

#[test]
fn invalid_utf8_offsets_never_reach_the_change_filter() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let source = "a💡\r\nz\n";
    let mut state = EditorState::with_extensions(
        source,
        change_filter(move |_, _| {
            count.fetch_add(1, Ordering::Relaxed);
            ChangePermission::Reject
        }),
    )
    .unwrap();
    let split = ChangeSet::single(Change::new(2..5, "")).unwrap();
    assert_eq!(
        state.update(Transaction::new(split)),
        Err(EditError::InvalidRange)
    );
    let insert = state.changes([(0..0, "é")]).unwrap();
    let invalid = Transaction::new(insert).with_selection(EditorSelection::single(1, 1));
    assert_eq!(state.update(invalid), Err(EditError::InvalidSelection));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(state.text().as_str(), source);
    assert_eq!(state.selection(), &EditorSelection::single(0, 0));
}
