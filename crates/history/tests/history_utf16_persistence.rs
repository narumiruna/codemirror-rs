//! Persistence and replay against SHA-512-pinned CodeMirror commands 6.11.2 and state 6.7.6.
//! Regenerate with `node crates/history/tests/fixtures/history_utf16_persistence.mjs <archives>`.

use codemirror_history::History;
use codemirror_state::{
    ALLOW_MULTIPLE_SELECTIONS, Change, ChangeSet, EditError, EditorSelection, EditorState,
    Extension, HISTORY_INFER_SELECTION, HistoryIsolation, LINE_SEPARATOR, SerializationError, Text,
    Transaction,
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/history_utf16_persistence.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn config(case: &Value) -> Extension {
    Extension::group([
        EditorState::history_config(None, None),
        LINE_SEPARATOR.of(case["separator"].as_str().unwrap().to_owned()),
        ALLOW_MULTIPLE_SELECTIONS.of(true),
        HISTORY_INFER_SELECTION.of(()),
    ])
}

fn text(lines: &Value) -> Text {
    Text::from_lines(
        &lines
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect::<Vec<_>>(),
    )
}

fn snapshot(history: &History<()>) -> Value {
    let state = history.state();
    json!({
        "lines": state.text().to_lines(),
        "selection": state.selection().to_utf16_json(state.text()).unwrap(),
        "depth": [history.undo_depth(), history.redo_depth()],
        "canSelect": [history.can_undo_selection(), history.can_redo_selection()],
    })
}

fn replay(history: &mut History<()>, command: &str) -> Value {
    let before = history.state().text().clone();
    let report = match command {
        "undo" => history.undo_reporting(true),
        "redo" => history.redo_reporting(true),
        "undoSelection" => history.undo_selection_reporting((), true),
        "redoSelection" => history.redo_selection_reporting((), true),
        _ => panic!("unknown replay command: {command}"),
    };
    let mut result = snapshot(history);
    result["command"] = json!(command);
    result["handled"] = json!(report.is_some());
    let mut changes = Value::Null;
    let mut proposed = Value::Null;
    if let Some(((), report)) = report {
        let proposal = report.replayed_transaction.unwrap();
        changes = proposal.changes().to_utf16_json(&before).unwrap();
        if let Some(applied) = report.changes {
            assert_eq!(changes, applied.to_utf16_json(&before).unwrap());
        } else {
            assert!(proposal.changes().is_empty());
        }
        proposed = proposal
            .selection()
            .unwrap()
            .to_utf16_json(history.state().text())
            .unwrap();
    }
    result["changes"] = changes;
    result["proposed"] = proposed;
    result
}

fn prepare(case: &Value) -> History<()> {
    let initial = text(&case["lines"]);
    let start = EditorSelection::from_utf16_json(&case["start"], &initial).unwrap();
    let state = EditorState::create_from_text(initial, Some(start), config(case)).unwrap();
    let mut history = History::new(state);
    for (i, step) in case["prepare"].as_array().unwrap().iter().enumerate() {
        if let Some(command) = step["command"].as_str() {
            assert_eq!(replay(&mut history, command)["handled"], true);
            continue;
        }
        let source = history.state().text();
        let changes = ChangeSet::new(
            step["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|change| {
                    let range = EditorSelection::from_utf16_json(
                        &json!({"ranges": [{"anchor": change["from"], "head": change["to"]}], "main": 0}),
                        source,
                    )
                    .unwrap()
                    .main()
                    .range();
                    Change::from_text(range, text(&change["insert"]))
                })
                .collect(),
        )
        .unwrap();
        let mut target = source.clone();
        changes.apply_to(&mut target).unwrap();
        let mut transaction = Transaction::new(changes)
            .isolate_history(HistoryIsolation::Full)
            .with_time(1000 + i as u64)
            .with_add_to_history(step["record"] != false);
        if let Some(selection) = step.get("selection") {
            transaction = transaction
                .with_selection(EditorSelection::from_utf16_json(selection, &target).unwrap());
        }
        history.update(transaction, (), |_| (None, ())).unwrap();
    }
    assert_eq!(snapshot(&history), case["saved"], "{}", case["name"]);
    history
}

#[test]
fn utf16_history_field_matches_upstream_save_restore_and_replay() {
    for case in cases().filter(|case| case.get("unsupported").is_none()) {
        let mut live = prepare(&case);
        let persisted = &case["persisted"];
        let field = live.to_utf16_json().unwrap();
        assert_eq!(field, persisted["history"], "{}", case["name"]);
        let mut state = live.state().to_utf16_json().unwrap();
        state["history"] = field;
        assert_eq!(&state, persisted, "{}", case["name"]);

        let wire = serde_json::to_string(&state).unwrap();
        let state: Value = serde_json::from_str(&wire).unwrap();
        let restored_state =
            EditorState::from_utf16_json_with_fields(&state, config(&case), &[]).unwrap();
        let mut restored = History::from_utf16_json(restored_state, &state["history"], ()).unwrap();
        assert_eq!(snapshot(&restored), case["saved"], "{}", case["name"]);
        assert_eq!(restored.to_utf16_json().unwrap(), state["history"]);
        for (i, expected) in case["restored"].as_array().unwrap().iter().enumerate() {
            let command = expected["command"].as_str().unwrap();
            assert_eq!(
                &replay(&mut live, command),
                expected,
                "{} live step {i}",
                case["name"]
            );
            assert_eq!(
                &replay(&mut restored, command),
                expected,
                "{} restored step {i}",
                case["name"]
            );
        }
    }
}

#[test]
fn byte_history_codec_does_not_preserve_the_upstream_wire_or_markers() {
    for case in cases().filter(|case| {
        case.get("unsupported").is_none()
            && case["persisted"]["history"]["done"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event.get("changes").is_some())
    }) {
        let history = prepare(&case);
        let persisted = &case["persisted"];
        let state =
            EditorState::from_utf16_json_with_fields(persisted, config(&case), &[]).unwrap();
        assert_ne!(history.to_json().unwrap(), persisted["history"]);
        assert!(History::from_json(state, &persisted["history"], ()).is_err());

        let wire = history.to_state_json().unwrap();
        let mut restored = History::from_state_json(&wire, config(&case), ()).unwrap();
        assert_eq!(restored.to_state_json().unwrap(), wire);
        let mut lost_lines = false;
        for step in case["restored"].as_array().unwrap() {
            let replayed = replay(&mut restored, step["command"].as_str().unwrap());
            if replayed["lines"] != step["lines"] {
                lost_lines = true;
                break;
            }
        }
        assert!(lost_lines, "{}", case["name"]);
    }
}

#[test]
fn deferred_mapping_is_rejected_on_both_sides_of_the_wire() {
    let mut ambiguous = Vec::new();
    for case in cases().filter(|case| case["unsupported"] == "mapped") {
        let history = prepare(&case);
        let persisted = &case["persisted"];
        let state =
            EditorState::from_utf16_json_with_fields(persisted, config(&case), &[]).unwrap();
        let error = history.to_utf16_json().unwrap_err();
        assert!(error.to_string().contains("deferred mappings"));
        for branch in ["done", "undone"] {
            let mut field = json!({"done": [], "undone": []});
            field[branch] = persisted["history"][branch].clone();
            assert_eq!(
                History::from_utf16_json(state.clone(), &field, ()).unwrap_err(),
                error
            );
        }
        ambiguous.push((history.to_state_json().unwrap(), persisted.clone()));
    }
    assert_eq!(ambiguous.len(), 2);
    assert_eq!(
        ambiguous[0].0, ambiguous[1].0,
        "same native data after deletion"
    );
    assert_ne!(
        ambiguous[0].1, ambiguous[1].1,
        "different upstream coordinates"
    );
}

#[test]
fn raw_crlf_is_rejected_in_the_current_or_reconstructed_text() {
    let state = EditorState::new("x\r\nz");
    let mut history = History::new(state.clone());
    let error = history.to_utf16_json().unwrap_err();
    assert!(error.to_string().contains("raw CRLF"));
    assert_eq!(
        History::from_utf16_json(state, &json!({"done": [], "undone": []}), ()).unwrap_err(),
        error,
    );

    // Remove only CR. The current text and inverse payload contain no CRLF.
    // The raw ending reappears only when replay joins the payload to the source.
    let change = ChangeSet::single(Change::new(1..2, "")).unwrap();
    history
        .update(Transaction::new(change), (), |_| (None, ()))
        .unwrap();
    assert_eq!(history.state().text().as_str(), "x\nz");
    assert_eq!(history.to_utf16_json().unwrap_err(), error);
    assert!(history.to_json().is_ok());

    // Also reject a raw LF in the supplied state if applying an explicit
    // content CR to it would produce a raw CRLF seam during replay.
    let wire = json!({"done": [{"changes": [1, [0, "\r"], 2],
        "startSelection": EditorSelection::single(0, 0).to_json(), "selectionsAfter": []}], "undone": []});
    assert_eq!(
        History::from_utf16_json(history.state().clone(), &wire, ()).unwrap_err(),
        error
    );
}

#[test]
fn rejects_positions_inside_surrogate_pairs_and_unpaired_surrogate_strings() {
    let split = EditorSelection::single(1, 1).to_json();
    for (key, value) in [
        ("changes", json!([[1, "x"], 1])),
        ("startSelection", split.clone()),
        ("selectionsAfter", json!([split])),
    ] {
        let mut event = json!({"changes": [2],
            "startSelection": EditorSelection::single(0, 0).to_json(), "selectionsAfter": []});
        event[key] = value;
        let wire = json!({"done": [event], "undone": []});
        assert_eq!(
            History::from_utf16_json(EditorState::new("😀"), &wire, ()).unwrap_err(),
            SerializationError::Edit(EditError::InvalidRange),
        );
    }
    let case = cases()
        .find(|case| case["unsupported"] == "surrogate")
        .unwrap();
    let payload = case["historyJson"].as_str().unwrap();
    assert!(payload.contains(r"\ud800"));
    assert!(serde_json::from_str::<Value>(payload).is_err());
}
