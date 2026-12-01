//! Source-length bounds on changeByRange results from @codemirror/state 6.7.6.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_state::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, Change, ChangeSet, EditError, EditorSelection, EditorState,
    MapMode, RangeEdit, SelectionRange, Text, transaction_filter,
};
use serde_json::{Value, json};

fn position(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

#[test]
fn per_range_changes_match_pinned_source_length_bounds() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/change_by_range_base_length.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let length = source.len();
        let mut state =
            EditorState::with_extensions(source, ALLOW_MULTIPLE_SELECTIONS.of(true)).unwrap();
        let calls = row["calls"].as_array().unwrap();
        let selection = EditorSelection::new(
            calls
                .iter()
                .map(|call| {
                    let pos = position(&call["at"]);
                    SelectionRange::new(pos, pos)
                })
                .collect(),
            position(&row["main"]),
        )
        .unwrap();
        state.set_selection(selection.clone()).unwrap();
        let mut pending = calls.iter();
        let tr = state
            .change_by_range(|range| {
                let call = pending.next().unwrap();
                assert_eq!(range.head(), position(&call["at"]), "{id}");
                let changes = if let Some(wire) = call["edit"].get("wire") {
                    ChangeSet::from_json(wire, state.text()).unwrap()
                } else if call["edit"].is_null() {
                    ChangeSet::default()
                } else {
                    let (from, to, insert): (usize, usize, String) =
                        serde_json::from_value(call["edit"].clone()).unwrap();
                    ChangeSet::single(Change::new(from..to, insert)).unwrap()
                };
                let head = position(&call["head"]);
                Ok(RangeEdit {
                    changes,
                    selection: SelectionRange::new(head, head),
                    effects: Vec::new(),
                })
            })
            .unwrap();
        assert!(pending.next().is_none(), "{id}");
        assert_eq!(state.text().as_str(), source, "{id}");
        assert_eq!(state.selection(), &selection, "{id}");
        let changes = tr.changes();
        assert_eq!(changes.to_json(length).unwrap(), row["wire"], "{id}");
        assert_eq!(json!(changes.is_empty()), row["empty"], "{id}");
        assert_eq!(
            json!(changes.map_pos(length, Assoc::Before)),
            row["mappedEnd"],
            "{id}"
        );
        assert_eq!(row["pastEnd"], "RangeError", "{id}");
        if let Some(mapped) = changes.map_pos_mode(length + 1, Assoc::Before, MapMode::Simple) {
            mismatches.push(format!("{id}: mapped past end to {mapped}"));
        }
        let mut peer = Text::new(row["peer"].as_str().unwrap());
        changes.apply_to(&mut peer).unwrap();
        assert_eq!(peer.as_str(), row["peerResult"], "{id}");

        for wrong in row["wrong"].as_array().unwrap() {
            let wrong_source = wrong["source"].as_str().unwrap();
            let mut text = Text::new(wrong_source);
            let hooks = Arc::new(AtomicUsize::new(0));
            let count = hooks.clone();
            let mut other = EditorState::with_extensions(
                wrong_source,
                transaction_filter(move |_, transaction| {
                    count.fetch_add(1, Ordering::Relaxed);
                    Ok(transaction)
                }),
            )
            .unwrap();
            let start_selection = other.selection().clone();
            let over = other
                .changes([(0..0, "?")])
                .unwrap()
                .desc(text.len())
                .unwrap();
            assert_eq!(wrong["apply"], "RangeError", "{id}");
            assert_eq!(wrong["map"], "Error", "{id}");
            for (operation, result) in [
                ("apply", changes.apply_to(&mut text)),
                ("rebase", changes.map(&over, false).map(|_| ())),
                ("dispatch", other.update(tr.clone())),
            ] {
                if result != Err(EditError::MismatchedLength) {
                    mismatches.push(format!("{id}: {operation} on {wrong_source:?}: {result:?}"));
                }
            }
            if text.as_str() != wrong_source
                || other.text().as_str() != wrong_source
                || other.selection() != &start_selection
                || hooks.load(Ordering::Relaxed) != 0
            {
                mismatches.push(format!(
                    "{id}: wrong-length reuse changed state or ran hooks"
                ));
            }
        }

        let inverse = changes.inverted(state.text()).unwrap();
        state.update(tr).unwrap();
        assert_eq!(state.text().as_str(), row["result"], "{id}");
        let heads: Vec<_> = state
            .selection()
            .ranges()
            .iter()
            .map(|r| r.head())
            .collect();
        assert_eq!(json!(heads), row["heads"], "{id}");
        assert_eq!(
            json!(state.selection().main_index()),
            row["resultMain"],
            "{id}"
        );
        let mut reverted = state.text().clone();
        inverse.apply_to(&mut reverted).unwrap();
        assert_eq!(reverted.as_str(), source, "{id}");
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
