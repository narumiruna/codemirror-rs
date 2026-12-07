//! Persistence and replay against SHA-512-pinned CodeMirror commands 6.11.2 and state 6.7.6.
//! Regenerate with `node crates/history/tests/fixtures/history_utf16_persistence.mjs <archives>`.

use codemirror_history::History;
use codemirror_state::{
    ALLOW_MULTIPLE_SELECTIONS, Change, ChangeSet, EditError, EditorSelection, EditorState,
    Extension, HISTORY_INFER_SELECTION, HistoryIsolation, LINE_SEPARATOR, LogicalUtf16,
    SerializationError, Text, Transaction,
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
    if let Some(raw) = lines.as_str() {
        return Text::new(raw);
    }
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
        "selection": LogicalUtf16(state.text()).encode_selection(state.selection()).unwrap(),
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
        let (wire, target) = LogicalUtf16(&before)
            .encode_changes(proposal.changes())
            .unwrap();
        changes = wire;
        if let Some(applied) = report.changes {
            assert_eq!(
                changes,
                LogicalUtf16(&before).encode_changes(&applied).unwrap().0
            );
        } else {
            assert!(proposal.changes().is_empty());
        }
        assert_eq!(&target, history.state().text());
        proposed = LogicalUtf16(&target)
            .encode_selection(proposal.selection().unwrap())
            .unwrap();
    }
    result["changes"] = changes;
    result["proposed"] = proposed;
    result
}

fn prepare(case: &Value) -> History<()> {
    prepare_with_checkpoints(case, |_, _| {})
}

fn prepare_with_checkpoints(
    case: &Value,
    mut check: impl FnMut(usize, &History<()>),
) -> History<()> {
    let initial = text(case.get("raw").unwrap_or(&case["lines"]));
    let start = LogicalUtf16(&initial)
        .decode_selection(&case["start"])
        .unwrap();
    let state = EditorState::create_from_text(initial, Some(start), config(case)).unwrap();
    let mut history = History::new(state);
    for (i, step) in case["prepare"].as_array().unwrap().iter().enumerate() {
        if let Some(command) = step["command"].as_str() {
            assert_eq!(replay(&mut history, command)["handled"], true);
            continue;
        }
        apply_step(&mut history, step, 1000 + i as u64);
        check(i, &history);
    }
    assert_eq!(snapshot(&history), case["saved"], "{}", case["name"]);
    history
}

fn apply_step(history: &mut History<()>, step: &Value, time: u64) {
    let source = history.state().text();
    let changes = ChangeSet::new(
        step["changes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|change| {
                let range = LogicalUtf16(source).decode_selection(
                    &json!({"ranges": [{"anchor": change["from"], "head": change["to"]}], "main": 0}),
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
        .with_time(time)
        .with_add_to_history(step["record"] != false);
    if let Some(selection) = step.get("selection") {
        transaction =
            transaction.with_selection(LogicalUtf16(&target).decode_selection(selection).unwrap());
    }
    history.update(transaction, (), |_| (None, ())).unwrap();
}

#[test]
fn utf16_history_field_matches_upstream_save_restore_and_replay() {
    for case in cases().filter(|case| {
        case.get("unsupported").is_none() && case.get("raw").is_none() && case["deferred"] != true
    }) {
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
fn utf16_history_projects_raw_crlf_without_rewriting_unchanged_bytes() {
    for case in cases().filter(|case| case.get("raw").is_some() && case["deferred"] != true) {
        let mut live = prepare(&case);
        let persisted = &case["persisted"];
        let field = live.to_utf16_json().unwrap();
        assert_eq!(field, persisted["history"], "{}", case["name"]);
        let mut state = live.state().to_utf16_json().unwrap();
        state["history"] = field;
        assert_eq!(&state, persisted, "{}", case["name"]);

        let mut restored =
            History::from_utf16_json(live.state().clone(), &state["history"], ()).unwrap();
        assert_eq!(restored.to_utf16_json().unwrap(), state["history"]);
        assert_eq!(restored.state().text(), live.state().text());
        let bytes: &[(&str, &str)] = match case["name"].as_str().unwrap() {
            "raw CRLF in both branches" => &[
                ("😀é\r\n🦊\r\nη\r\n🦀", "😀é\r\n🦊\nη\r\n🦀"),
                ("😀é\r\nλ\r\n界\r\n🦀", "😀é\r\nλ\r\n界\r\n🦀"),
                ("😀é\r\n猫\r\nβ\r\n🦀", "😀é\r\n猫\nβ\r\n🦀"),
                ("😀é\r\nλ\r\n界\r\n🦀", "😀é\r\nλ\r\n界\r\n🦀"),
                ("😀é\r\n🦊\r\nη\r\n🦀", "😀é\r\n🦊\nη\r\n🦀"),
            ],
            "content CR next to a stored LF" => &[
                ("a😀\r\nα\n🦀\r\nΩ\r\nz", "a😀\r\nα\n🦀\r\nΩ\r\nz"),
                ("a😀\r\né\r\nz", "a😀\r\né\r\nz"),
                ("a😀\r\nα\n🦀\r\nΩ\r\nz", "a😀\r\nα\n🦀\r\nΩ\r\nz"),
            ],
            name => panic!("no native byte expectations for {name}"),
        };
        let steps = case["restored"].as_array().unwrap();
        assert_eq!(steps.len(), bytes.len());
        for (expected, &(live_bytes, restored_bytes)) in steps.iter().zip(bytes) {
            let command = expected["command"].as_str().unwrap();
            assert_eq!(&replay(&mut live, command), expected, "{}", case["name"]);
            assert_eq!(
                &replay(&mut restored, command),
                expected,
                "{}",
                case["name"]
            );
            assert_eq!(live.state().text().as_str(), live_bytes);
            assert_eq!(restored.state().text().as_str(), restored_bytes);
            assert_eq!(
                live.to_utf16_json().unwrap(),
                restored.to_utf16_json().unwrap()
            );
        }
    }
}

#[test]
fn byte_history_codec_does_not_preserve_the_upstream_wire_or_markers() {
    for case in cases().filter(|case| {
        case.get("unsupported").is_none()
            && case.get("raw").is_none()
            && case["deferred"] != true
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
fn exports_exact_deferred_maps_and_preserves_live_replay() {
    for case in cases().filter(|case| case["deferred"] == true) {
        let name = case["name"].as_str().unwrap();
        let mut checkpoints = case["checkpoints"].as_array().unwrap().iter().peekable();
        let mut live = prepare_with_checkpoints(&case, |i, history| {
            if let Some(expected) = checkpoints.next_if(|expected| expected["step"] == i) {
                let field = history
                    .to_utf16_json()
                    .unwrap_or_else(|error| panic!("{name} map at step {i}: {error}"));
                assert_eq!(field, expected["history"], "{name} map at step {i}");
            }
        });
        assert!(checkpoints.next().is_none(), "{name}");
        let mut saved = live.state().to_utf16_json().unwrap();
        saved["history"] = live.to_utf16_json().unwrap();
        assert_eq!(saved, case["persisted"], "{name}");

        for (i, expected) in case["restored"].as_array().unwrap().iter().enumerate() {
            let mut actual = replay(&mut live, expected["command"].as_str().unwrap());
            actual["history"] = live.to_utf16_json().unwrap();
            assert_eq!(&actual, expected, "{name} replay {i}");
        }
    }
}

#[test]
fn imports_and_reexports_lazy_branches_through_replay_and_new_updates() {
    for case in cases().filter(|case| case["deferred"] == true) {
        let name = case["name"].as_str().unwrap();
        let live = prepare(&case);
        let field = &case["persisted"]["history"];
        let restore = || {
            let history = History::from_utf16_json(live.state().clone(), field, ())
                .unwrap_or_else(|error| panic!("{name} import: {error}"));
            assert_eq!(
                &history.to_utf16_json().unwrap(),
                field,
                "{name} initial wire"
            );
            assert_eq!(snapshot(&history), case["saved"], "{name}");
            assert_eq!(history.state().text(), live.state().text(), "{name}");
            if name == "two insertion-only branch maps" {
                let bytes = history.to_state_json().unwrap();
                let restored = History::from_state_json(&bytes, config(&case), ()).unwrap();
                assert_eq!(restored.to_utf16_json().unwrap(), *field);
                return restored; // Check every subsequent replay from the byte save.
            }
            assert!(
                history
                    .to_json()
                    .unwrap_err()
                    .to_string()
                    .contains("unknown byte geometry"),
                "{name}"
            );
            history
        };
        let mut restored = restore();
        for (i, expected) in case["restored"].as_array().unwrap().iter().enumerate() {
            let mut actual = replay(&mut restored, expected["command"].as_str().unwrap());
            actual["history"] = restored.to_utf16_json().unwrap();
            assert_eq!(&actual, expected, "{name} restored replay {i}");
            if case.get("raw").is_some() {
                assert!(restored.state().text().as_str().starts_with("😀\r\n"));
            }
        }
        assert!(
            restored.to_json().is_ok(),
            "{name}: no opaque geometry after replay"
        );
        if let Some(steps) = case["continueWith"].as_array() {
            let mut restored = restore();
            let continued = case["continued"].as_array().unwrap();
            assert_eq!(steps.len(), continued.len(), "{name}");
            for (i, (step, expected)) in steps.iter().zip(continued).enumerate() {
                let mut actual = if let Some(command) = step.as_str() {
                    replay(&mut restored, command)
                } else {
                    apply_step(&mut restored, step, 3000 + i as u64);
                    snapshot(&restored)
                };
                actual["history"] = restored.to_utf16_json().unwrap();
                assert_eq!(&actual, expected, "{name} continued step {i}");
                let again =
                    History::from_utf16_json(restored.state().clone(), &actual["history"], ())
                        .unwrap();
                assert_eq!(
                    again.to_utf16_json().unwrap(),
                    actual["history"],
                    "{name} reimport step {i}"
                );
                if i == 0 {
                    assert!(
                        restored.to_json().is_err(),
                        "{name}: new map still depends on opaque geometry"
                    );
                }
            }
        }
    }
}

#[test]
fn byte_only_deferred_history_cannot_be_exported_as_utf16() {
    let mut ambiguous = Vec::new();
    for case in cases().filter(|case| {
        case["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("deferred mapping removed"))
    }) {
        let history = prepare(&case);
        let persisted = &case["persisted"];
        let native = history.to_state_json().unwrap();
        let restored = History::from_state_json(&native, config(&case), ()).unwrap();
        assert_eq!(restored.to_state_json().unwrap(), native);
        let error = restored.to_utf16_json().unwrap_err();
        assert!(error.to_string().contains("deferred mappings"));
        ambiguous.push((native, persisted.clone()));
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
fn native_mapped_wire_still_replays_exactly_without_runtime_geometry() {
    let case = cases()
        .find(|case| case["name"] == "mapped raw CRLF with unequal replacement widths")
        .unwrap();
    let mut live = prepare(&case);
    let wire = live.to_state_json().unwrap();
    let mut restored = History::from_state_json(&wire, config(&case), ()).unwrap();
    assert_eq!(restored.to_state_json().unwrap(), wire);

    let changes = ChangeSet::single(Change::new(0..4, "é")).unwrap();
    let transaction = Transaction::new(changes).with_add_to_history(false);
    for history in [&mut live, &mut restored] {
        history
            .update(transaction.clone(), (), |_| (None, ()))
            .unwrap();
    }
    assert!(live.to_utf16_json().is_ok());
    assert!(restored.to_utf16_json().is_err());
    assert_eq!(
        restored.to_state_json().unwrap(),
        live.to_state_json().unwrap()
    );

    for expected in case["restored"].as_array().unwrap() {
        let command = expected["command"].as_str().unwrap();
        assert_eq!(replay(&mut restored, command), replay(&mut live, command));
        assert_eq!(
            restored.to_state_json().unwrap(),
            live.to_state_json().unwrap()
        );
    }
    assert_eq!(
        restored.to_utf16_json().unwrap(),
        live.to_utf16_json().unwrap()
    );
}

fn event(changes: Value) -> Value {
    json!({"changes": changes, "startSelection": EditorSelection::single(0, 0).to_json(),
        "selectionsAfter": []})
}

fn mapped_event(changes: Value, map: Value) -> Value {
    let mut event = event(changes);
    event["mapped"] = map;
    event
}

#[test]
fn deferred_import_checks_lengths_and_known_boundaries_in_both_branches() {
    let selection = |pos| EditorSelection::single(pos, pos).to_json();
    let valid_top = || mapped_event(json!([3]), json!([2, -1, 3, 0, 1, -1]));
    let mut split_selection = event(json!([6]));
    split_selection["selectionsAfter"] = json!([selection(1)]);
    let mut split_start = event(json!([6]));
    split_start["startSelection"] = selection(1);
    for (doc, events, error) in [
        (
            "😀x",
            json!([mapped_event(json!([3]), json!([2, -1, 3, 0, 2, -1]))]),
            EditError::MismatchedLength,
        ),
        (
            "😀x",
            json!([mapped_event(json!([3]), json!([1, -1, 3, 0, 2, -1]))]),
            EditError::InvalidRange,
        ),
        (
            "😀x",
            json!([event(json!([7])), valid_top()]),
            EditError::MismatchedLength,
        ),
        (
            "😀x",
            json!([event(json!([[1, "a"], 5])), valid_top()]),
            EditError::InvalidRange,
        ),
        (
            "😀x",
            json!([split_selection, valid_top()]),
            EditError::InvalidRange,
        ),
        (
            "😀x",
            json!([split_start, valid_top()]),
            EditError::InvalidRange,
        ),
        // Both lazy edits have valid geometry. Only the *reachable* older
        // edit makes its inserted CR join the unchanged raw LF.
        (
            "x\nz",
            json!([
                event(json!([[1, "a\r"], 4])),
                mapped_event(json!([3]), json!([1, -1, 2, 0, 2, -1]))
            ]),
            EditError::InvalidRange,
        ),
        // Reversing a pure insertion cannot manufacture a raw CRLF either.
        (
            "x\rQ\nz",
            json!([mapped_event(json!([5]), json!([2, -1, 0, 1, 2, -1]))]),
            EditError::InvalidRange,
        ),
    ] {
        for side in ["done", "undone"] {
            let mut wire = json!({"done": [], "undone": []});
            wire[side] = events.clone();
            assert_eq!(
                History::from_utf16_json(EditorState::new(doc), &wire, ()).unwrap_err(),
                error.into(),
                "{doc:?}, {side}: {events}"
            );
        }
    }
}

#[test]
fn preserves_split_unchanged_sections_in_opaque_geometry() {
    for line in include_str!("fixtures/history_utf16_mapped_sections.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let state = EditorState::new(row["doc"].as_str().unwrap());
        let mut history = History::from_utf16_json(state, &row["wire"], ()).unwrap();
        assert_eq!(history.to_utf16_json().unwrap(), row["wire"]);
        assert!(history.to_json().is_err());
        for step in row["steps"].as_array().unwrap() {
            let replayed = if row["side"] == "done" {
                history.undo()
            } else {
                history.redo()
            };
            assert_eq!(replayed, Some(()));
            assert_eq!(history.state().text().as_str(), step["doc"]);
            assert_eq!(history.state().selection().to_json(), step["selection"]);
            assert_eq!(history.to_utf16_json().unwrap(), step["history"]);
        }
        assert!(history.to_json().is_ok());
    }
}

#[test]
fn large_opaque_width_requires_no_text_and_maps_interior_positions() {
    let width = usize::MAX / 16;
    let middle = width / 2;
    let mut older = event(json!([2 + middle, [1, "λ"], width - middle + 1]));
    older["startSelection"] = EditorSelection::single(3 + middle, 3 + middle).to_json();
    older["selectionsAfter"] = json!([EditorSelection::single(2 + middle, 2 + middle).to_json()]);
    let wire = json!({"done": [older, mapped_event(json!([3, [1, "t"]]),
        json!([2, -1, width, 0, 2, -1]))], "undone": []});
    let mut history = History::from_utf16_json(EditorState::new("😀éx"), &wire, ()).unwrap();
    assert_eq!(history.to_utf16_json().unwrap(), wire);
    assert!(history.to_state_json().is_err());
    assert_eq!(history.undo(), Some(()));
    assert_eq!(history.state().text().as_str(), "😀ét");
    let mapped = history.to_utf16_json().unwrap();
    assert_eq!(
        mapped["done"][0]["mapped"],
        json!([2, -1, middle, 0, 1, -1, width - middle - 1, 0, 2, -1])
    );
    assert_eq!(history.undo(), Some(()));
    assert_eq!(history.state().text().as_str(), "😀λét");
    assert_eq!(history.state().selection(), &EditorSelection::single(6, 6));
    assert!(history.to_state_json().is_ok());
}

#[test]
fn insertion_only_import_can_export_exact_native_offsets() {
    let state = EditorState::new("α🐙xyz");
    let wire = json!({"done": [event(json!([3, [1, "p"]])),
        mapped_event(json!([5, [1, "Q"]]), json!([1, -1, 0, 2, 3, -1]))], "undone": []});
    let mut history = History::from_utf16_json(state.clone(), &wire, ()).unwrap();
    assert_eq!(history.to_utf16_json().unwrap(), wire);
    let native = history.to_json().unwrap();
    assert_eq!(native["done"][1]["mapped"], json!([2, -1, 0, 4, 3, -1]));
    assert_eq!(native["done"][0]["changes"], json!([4, [1, "p"]]));
    let mut legacy = History::from_json(state, &native, ()).unwrap();
    for expected in ["α🐙xyQ", "α🐙xyp"] {
        for replay in [&mut history, &mut legacy] {
            assert_eq!(replay.undo(), Some(()));
            assert_eq!(replay.state().text().as_str(), expected);
        }
    }
}

#[test]
fn raw_crlf_counts_once_in_exact_wire_sections() {
    let state = EditorState::new("😀\r\nz");
    let changes = json!([2, 1, [0], [0, "", ""], 1]);
    let wire = json!({"done": [event(changes)], "undone": []});
    let mut history = History::from_utf16_json(state.clone(), &wire, ()).unwrap();
    assert_eq!(history.to_utf16_json().unwrap(), wire);
    assert!(history.undo().is_some());
    assert_eq!(history.state().text().as_str(), "😀\r\n\nz");
    assert!(history.redo().is_some());
    assert_eq!(history.state().text(), state.text());

    for (changes, error) in [
        (json!([5]), EditError::MismatchedLength), // Native UTF-16 length.
        (json!([3]), EditError::MismatchedLength), // Missing the last scalar.
        (json!([1, 3]), EditError::InvalidRange),  // Inside the emoji.
    ] {
        let wire = json!({"done": [event(changes)], "undone": []});
        assert_eq!(
            History::from_utf16_json(state.clone(), &wire, ()).unwrap_err(),
            error.into()
        );
    }
}

#[test]
fn standalone_utf16_and_byte_codecs_keep_raw_crlf_contracts() {
    let state = EditorState::new("😀\r\nz");
    let source = state.text();
    let between_cr_and_lf = EditorSelection::single(5, 5);
    let standalone_selection = EditorSelection::single(3, 3).to_json();
    assert_eq!(
        between_cr_and_lf.to_utf16_json(source).unwrap(),
        standalone_selection
    );
    assert_eq!(
        EditorSelection::from_utf16_json(&standalone_selection, source).unwrap(),
        between_cr_and_lf
    );

    let change = ChangeSet::single(Change::new(6..7, "λ\r\n")).unwrap();
    let standalone_changes = json!([4, [1, "λ\r", ""]]);
    assert_eq!(change.to_utf16_json(source).unwrap(), standalone_changes);
    assert_eq!(
        ChangeSet::from_utf16_json(&standalone_changes, source)
            .unwrap()
            .to_utf16_json(source)
            .unwrap(),
        standalone_changes
    );
    assert_eq!(
        change.to_json(source.len()).unwrap(),
        json!([6, [1, "λ\r", ""]])
    );

    let mut history = History::new(state);
    let remove = ChangeSet::single(Change::new(4..6, "")).unwrap();
    history
        .update(Transaction::new(remove), (), |_| (None, ()))
        .unwrap();
    let wire = history.to_state_json().unwrap();
    let mut byte_event = event(json!([4, [0, "\r", ""], 1]));
    byte_event["oppositeSelection"] = EditorSelection::single(0, 0).to_json();
    assert_eq!(wire["history"], json!({"done": [byte_event], "undone": []}));
    let mut restored = History::from_state_json(&wire, Extension::default(), ()).unwrap();
    assert!(restored.undo().is_some());
    assert_eq!(restored.state().to_json()["doc"], "😀\r\nz");
}

#[test]
fn known_raw_crlf_seams_replay_as_pinned_whole_break_edits() {
    for row in include_str!("fixtures/history_raw_breaks.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let source = case["source"].as_str().unwrap();
        let target = case["target"].as_str().unwrap();
        let edits: Vec<(usize, usize, String)> =
            serde_json::from_value(case["bytes"].clone()).unwrap();
        let changes = ChangeSet::new(
            edits
                .into_iter()
                .map(|(from, to, insert)| Change::new(from..to, insert))
                .collect(),
        )
        .unwrap();
        let mut state = EditorState::new(source);
        state
            .set_selection(EditorSelection::single(source.len(), 0))
            .unwrap();
        let mut live = History::new(state);
        live.update(Transaction::new(changes), (), |_| (None, ()))
            .unwrap();
        let mut restored =
            History::from_utf16_json(live.state().clone(), &live.to_utf16_json().unwrap(), ())
                .unwrap();
        for (index, expected) in case["steps"].as_array().unwrap().iter().enumerate() {
            for history in [&mut live, &mut restored] {
                if index % 2 == 1 {
                    assert_eq!(history.undo(), Some(()));
                } else if index != 0 {
                    assert_eq!(history.redo(), Some(()));
                }
                let state = history.state();
                let actual = json!({"lines": state.text().to_lines(),
                    "selection": LogicalUtf16(state.text()).encode_selection(state.selection()).unwrap(),
                    "history": history.to_utf16_json().unwrap()});
                assert_eq!(&actual, expected, "{} step {index}", case["name"]);
            }
            assert_eq!(
                live.state().text().as_str(),
                if index % 2 == 0 { target } else { source }
            );
            if target.ends_with("\r\n") {
                assert!(restored.state().text().as_str().ends_with("\r\n"));
            }
        }
    }
}

#[test]
fn raw_crlf_rejects_split_selection_endpoints_on_export() {
    let error = SerializationError::Edit(EditError::InvalidRange);
    for changes in [
        ChangeSet::default(),
        ChangeSet::single(Change::new(3..4, "!")).unwrap(),
    ] {
        let mut history = History::new(EditorState::new("x\r\nz"));
        history
            .set_selection(EditorSelection::single(2, 2))
            .unwrap();
        history
            .update(
                Transaction::new(changes).with_selection(EditorSelection::single(0, 0)),
                (),
                |_| (None, ()),
            )
            .unwrap();
        assert_eq!(history.to_utf16_json().unwrap_err(), error);
        assert!(history.to_json().is_ok());
    }
}

#[test]
fn deferred_break_maps_match_the_pin_before_and_after_opaque_restore() {
    fn edit(history: &mut History<()>, from: usize, to: usize, insert: &str, record: bool) {
        let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
        let tr = Transaction::new(changes)
            .with_add_to_history(record)
            .isolate_history(HistoryIsolation::Full);
        history.update(tr, (), |_| (None, ())).unwrap();
    }
    for row in include_str!("fixtures/history_deferred_breaks.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let source = case["source"].as_str().unwrap();
        let mut live = History::new(EditorState::new(source));
        for ch in ["A", "B", "C", "D"] {
            edit(&mut live, 0, 1, ch, true);
        }
        assert_eq!(live.undo(), Some(()));
        assert_eq!(live.undo(), Some(()));
        let at = source.find('👾').unwrap();
        edit(&mut live, at, at + 4, "", false);
        let field = &case["checkpoint"]["history"];
        assert_eq!(live.to_utf16_json().unwrap(), *field);
        let mut opaque = History::from_utf16_json(live.state().clone(), field, ()).unwrap();
        assert!(opaque.to_json().is_err());
        let from = case["from"].as_u64().unwrap() as usize;
        let to = case["to"].as_u64().unwrap() as usize;
        let insert = case["insert"].as_str().unwrap();
        let mut raw = source.replace('👾', "");
        raw.replace_range(from..to, insert);
        for history in [&mut live, &mut opaque] {
            edit(history, from, to, insert, false);
        }
        let field = live.to_utf16_json().unwrap();
        let mut restored = History::from_utf16_json(live.state().clone(), &field, ()).unwrap();
        for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            for history in [&mut live, &mut opaque, &mut restored] {
                match i {
                    0 => (),
                    1 | 2 | 7 | 8 => assert_eq!(history.undo(), Some(())),
                    _ => assert_eq!(history.redo(), Some(())),
                }
                let state = history.state();
                assert_eq!(&state.text().as_str()[1..], &raw[1..]);
                assert_eq!(
                    json!({"lines":state.text().to_lines(),
                    "selection": LogicalUtf16(state.text()).encode_selection(state.selection()).unwrap(),
                    "history":history.to_utf16_json().unwrap()}),
                    *step,
                    "{source:?} step {i}"
                );
            }
        }
    }
}

#[test]
fn widening_a_map_must_not_erase_an_older_edit_to_the_surviving_half() {
    let mut history = History::new(EditorState::new("a\nz"));
    for (range, insert, record) in [(1..1, "\r", true), (3..4, "!", true), (2..3, "", false)] {
        let changes = ChangeSet::single(Change::new(range, insert)).unwrap();
        let tr = Transaction::new(changes)
            .with_add_to_history(record)
            .isolate_history(HistoryIsolation::Full);
        history.update(tr, (), |_| (None, ())).unwrap();
    }
    assert_eq!(
        history.to_utf16_json().unwrap_err(),
        SerializationError::Edit(EditError::InvalidRange)
    );
    assert_eq!(history.undo(), Some(()));
    assert_eq!(history.state().text().as_str(), "a\rz");
    assert_eq!(history.undo(), Some(()));
    assert_eq!(history.state().text().as_str(), "az");
}

#[test]
fn older_caret_in_a_widened_map_cannot_be_exported_as_a_logical_offset() {
    let mut state = EditorState::new("ax\rQ\nz");
    state.set_selection(EditorSelection::single(3, 3)).unwrap();
    let mut history = History::new(state);
    for (range, insert, record) in [(0..1, "A", true), (5..6, "Z", true), (3..4, "", false)] {
        let changes = ChangeSet::single(Change::new(range, insert)).unwrap();
        let tr = Transaction::new(changes)
            .with_selection(EditorSelection::single(0, 0))
            .with_add_to_history(record)
            .isolate_history(HistoryIsolation::Full);
        history.update(tr, (), |_| (None, ())).unwrap();
    }
    assert_eq!(
        history.to_utf16_json().unwrap_err(),
        SerializationError::Edit(EditError::InvalidSelection)
    );
    assert_eq!(history.undo(), Some(()));
    assert_eq!(history.undo(), Some(()));
    assert_eq!(history.state().text().as_str(), "ax\r\nz");
    assert_eq!(history.state().selection(), &EditorSelection::single(3, 3));
}

#[test]
fn raw_lf_cannot_absorb_content_cr_during_import() {
    for (source, changes) in [
        ("x\nz", json!([1, [0, "\r"], 2])),
        ("\rx\nz", json!([1, [1], 2])), // Removing intervening content joins two gaps.
    ] {
        let state = EditorState::new(source);
        for branch in ["done", "undone"] {
            let mut wire = json!({"done": [], "undone": []});
            wire[branch] = json!([event(changes.clone())]);
            assert_eq!(
                History::from_utf16_json(state.clone(), &wire, ()).unwrap_err(),
                SerializationError::Edit(EditError::InvalidRange)
            );
        }
    }

    // The same bytes are not ambiguous when the LF is an explicit separator.
    let state =
        EditorState::create_from_text(Text::from_lines(&["x", "z"]), None, Extension::default())
            .unwrap();
    let wire = json!({"done": [event(json!([1, [0, "\r"], 2]))], "undone": []});
    let mut history = History::from_utf16_json(state, &wire, ()).unwrap();
    assert!(history.undo().is_some());
    assert_eq!(history.state().text().as_str(), "x\r\nz");
    assert_eq!(history.state().text().to_lines(), ["x\r", "z"]);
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
