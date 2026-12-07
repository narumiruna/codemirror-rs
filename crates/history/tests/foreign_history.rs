//! Restore hand-authored history fields, not native round trips. The fixture
//! preserves lone-surrogate JSON escapes by carrying the wire as a string.
use codemirror_history::utf16::{
    can_redo_selection, can_undo_selection, history_field_json, installed_history, redo,
    redo_depth, redo_selection, undo, undo_depth, undo_selection,
};
use codemirror_state::{
    EditError, Transaction,
    utf16::{Change, ChangeSet, EditorState, Extension, StateConfig, Text, TransactionPlan},
};
use serde_json::{Value, json};

fn restore(wire: &str) -> EditorState {
    EditorState::from_json_with_extensions(
        wire,
        Extension::group([
            installed_history(Default::default()),
            StateConfig::new(&[], true).into(),
        ]),
        &[history_field_json("history")],
    )
    .unwrap()
}
fn check(state: &EditorState, want: &Value, label: &str) {
    assert_eq!(
        state
            .to_json_with_fields(&[history_field_json("history")])
            .unwrap(),
        want["wire"],
        "{label}"
    );
    assert_eq!(
        json!([
            undo_depth(state).unwrap(),
            redo_depth(state).unwrap(),
            can_undo_selection(state).unwrap(),
            can_redo_selection(state).unwrap()
        ]),
        want["queries"],
        "{label}"
    );
}
fn run(state: &EditorState, op: &str) -> Result<Option<(EditorState, bool)>, EditError> {
    if op == "remote" {
        let mut p = TransactionPlan::new(ChangeSet::of(
            state.text().len(),
            [Change::new(0..0, Text::from_lines(&[&[33]])?)],
        )?);
        p.annotations
            .push(Transaction::add_to_history_annotation().of(false));
        return Ok(Some((p.apply(state)?.state, false)));
    }
    let command = match op {
        "undo" => undo,
        "redo" => redo,
        "undoSelection" => undo_selection,
        "redoSelection" => redo_selection,
        _ => panic!("unknown {op}"),
    };
    command(state)?
        .map(|p| {
            let set = p.plan().selection.is_some();
            Ok((p.apply()?.state, set))
        })
        .transpose()
}
#[test]
fn foreign_branches_replay_where_the_pinned_field_defines_a_result() {
    for line in include_str!("fixtures/foreign_history.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let label = case["name"].as_str().unwrap();
        let mut state = restore(case["source"].as_str().unwrap());
        check(&state, &case["initial"], label);
        for step in case["steps"].as_array().unwrap() {
            let op = step["op"].as_str().unwrap();
            let result = run(&state, op);
            if step["error"] == "TypeError" {
                // Upstream accessed missing selection/mapping data. Return
                // a checked error without installing a partial new field.
                assert!(result.is_err(), "{label}: {op}");
                continue;
            }
            let next = result.unwrap_or_else(|e| panic!("{label}: {op}: {e:?}"));
            assert_eq!(json!(next.is_some()), step["handled"], "{label}: {op}");
            if let Some((next, set)) = next {
                assert_eq!(json!(set), step["selectionSet"]);
                state = next
            }
            check(&state, step, label);
        }
    }
}
