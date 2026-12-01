//! Source length checks observed with @codemirror/state 6.7.6.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_state::{
    Assoc, Change, ChangeSet, ChangeSpec, EditError, EditorSelection, EditorState, MapMode, Text,
    Transaction, transaction_filter,
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/change_spec_base_length.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn build(row: &Value, base: &EditorState) -> ChangeSet {
    let edits: Vec<(usize, usize, String)> = serde_json::from_value(row["edits"].clone()).unwrap();
    match row["builder"].as_str().unwrap() {
        "flat" => base.changes(edits.iter().map(|(from, to, insert)| (*from..*to, insert))),
        "group" => {
            let group: Vec<_> = edits
                .iter()
                .map(|(from, to, insert)| ChangeSpec::String(*from..*to, insert))
                .collect();
            base.changes_from_specs(&[ChangeSpec::Group(&[]), ChangeSpec::Group(&group)])
        }
        "set" => {
            let [(from, to, insert)] = edits.as_slice() else {
                panic!("expected one prebuilt edit");
            };
            let set = ChangeSet::single(Change::new(*from..*to, insert)).unwrap();
            base.changes_from_specs(&[ChangeSpec::Set(&set)])
        }
        builder => panic!("unknown builder: {builder}"),
    }
    .unwrap()
}

#[test]
fn state_specs_match_pinned_application_and_mapping_bounds() {
    for row in rows() {
        let id = row["id"].as_str().unwrap();
        let base = EditorState::from_text(Text::new(row["source"].as_str().unwrap()));
        let changes = build(&row, &base);
        let mut edited = base.text().clone();
        changes.apply_to(&mut edited).unwrap();
        assert_eq!(json!(edited.as_str()), row["applied"], "{id}");
        assert_eq!(json!(changes.is_empty()), row["empty"], "{id}");
        let end = base.text().len();
        assert_eq!(
            json!(changes.map_pos(end, Assoc::Before)),
            row["mappedEnd"],
            "{id}"
        );
        changes
            .inverted(base.text())
            .unwrap()
            .apply_to(&mut edited)
            .unwrap();
        assert_eq!(&edited, base.text(), "{id}");
        assert_eq!(row["pastEnd"], "RangeError", "{id}");
        assert_eq!(
            changes.map_pos_mode(end + 1, Assoc::Before, MapMode::Simple),
            None,
            "{id}"
        );
    }
}

#[test]
fn incompatible_lengths_reject_application_reuse_and_rebase() {
    for row in rows() {
        let id = row["id"].as_str().unwrap();
        let changes = build(
            &row,
            &EditorState::from_text(Text::new(row["source"].as_str().unwrap())),
        );
        for wrong in row["wrong"].as_array().unwrap() {
            let source = wrong["source"].as_str().unwrap();
            let mut text = Text::new(source);
            let other = EditorState::from_text(text.clone());
            let over = other
                .changes([(0..0, "_")])
                .unwrap()
                .desc(text.len())
                .unwrap();
            assert_eq!(wrong["apply"], "RangeError", "{id}");
            assert_eq!(
                changes.apply_to(&mut text),
                Err(EditError::MismatchedLength),
                "{id}"
            );
            assert_eq!(text.as_str(), source, "{id}");
            assert_eq!(wrong["asSpec"], "RangeError", "{id}");
            assert_eq!(
                other.changes_from_specs(&[ChangeSpec::Set(&changes)]),
                Err(EditError::MismatchedLength),
                "{id}"
            );
            assert_eq!(wrong["map"], "Error", "{id}");
            assert_eq!(
                changes.map(&over, false),
                Err(EditError::MismatchedLength),
                "{id}"
            );
        }
    }
}

#[test]
fn wrong_length_transactions_do_not_run_hooks_or_change_state() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let filter = transaction_filter(move |_, tr| {
        count.fetch_add(1, Ordering::Relaxed);
        Ok(tr)
    });
    let selection = EditorSelection::single(4, 3);
    let mut other = EditorState::create("abcd", Some(selection.clone()), filter).unwrap();
    let base = EditorState::new("abc");
    for changes in [
        base.changes([(1..2, "X")]).unwrap(),
        base.changes_from_specs(&[]).unwrap(),
    ] {
        let tr = Transaction::new(changes).with_selection(EditorSelection::single(1, 1));
        assert_eq!(other.update(tr), Err(EditError::MismatchedLength));
        assert_eq!(other.text().as_str(), "abcd");
        assert_eq!(other.selection(), &selection);
        assert_eq!(calls.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn same_length_reuse_keeps_raw_bytes_and_checks_scalar_boundaries() {
    let base = EditorState::from_text(Text::new("a\r\nz"));
    let changes = base.changes([(2..3, "x")]).unwrap();
    let mut valid = Text::new("b\r\nq");
    changes.apply_to(&mut valid).unwrap();
    assert_eq!(valid.as_str(), "b\rxq");
    let mut invalid = Text::new("aéz");
    assert_eq!(changes.apply_to(&mut invalid), Err(EditError::InvalidRange));
    assert_eq!(invalid.as_str(), "aéz");

    let raw = ChangeSet::single(Change::new(2..3, "x")).unwrap();
    let mut longer = Text::new("b\r\nqq");
    raw.apply_to(&mut longer).unwrap();
    assert_eq!(longer.as_str(), "b\rxqq");
}
