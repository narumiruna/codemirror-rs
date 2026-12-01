//! Panel keyboard replay from the SHA-512-verified npm archives for
//! @codemirror/lint 6.9.8, @codemirror/state 6.7.6, and @codemirror/view 6.44.0.
//! To recapture, run from the repository root:
//! `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/parity-tests/tests/fixtures/lint_panel_keys.mjs`
//! The oracle converts browser UTF-16 positions to original UTF-8 bytes.

use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Change, ChangeSet, EditorState, Transaction,
    lint::{
        Action, Diagnostic, LintPanelKeyAction, LintState, Severity, lint_panel_action_keys,
        lint_panel_key_action, open_lint_panel, run_action, set_diagnostics_for,
    },
    view::keymap::{KeyEvent, KeyModifiers},
};
use serde_json::{Value, json};

fn index(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn change(range: Range<usize>, insert: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(range, insert)).unwrap())
}

fn dispatch(state: &mut EditorState, transaction: Transaction, log: &mut Vec<Value>) {
    log.push(json!({
        "selection": transaction.selection().is_some(),
        "scroll": transaction.scroll_into_view(),
        "changed": !transaction.changes().is_empty(),
    }));
    state.update(transaction).unwrap();
}

#[test]
fn diagnostics_panel_keys_match_the_pinned_browser() {
    for line in include_str!("fixtures/lint_panel_keys.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let mut state = EditorState::new(case["source"].as_str().unwrap());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let diagnostics: Vec<_> = case["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(row, entry)| {
                let mut diagnostic = Diagnostic::new(
                    index(&entry["from"])..index(&entry["to"]),
                    Severity::Warning,
                    entry["message"].as_str().unwrap(),
                );
                diagnostic.actions = entry["actions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .enumerate()
                    .map(|(index, label)| {
                        let calls = calls.clone();
                        Action::new(label.as_str().unwrap(), move |state, range| {
                            calls.lock().unwrap().push(json!({
                                "row": row, "index": index, "range": [range.start, range.end],
                                "text": state.text().slice(range).unwrap(),
                            }));
                            let end = state.text().len();
                            Ok(change(end..end, &index.to_string()))
                        })
                    })
                    .collect();
                diagnostic
            })
            .collect();
        let mut focus = "other";
        for step in case["steps"].as_array().unwrap() {
            let name = step["step"].as_str().unwrap();
            let mut transactions = Vec::new();
            let mut handled = None;
            if let Some(all) = step["publish"].as_bool() {
                let published = if all {
                    &diagnostics[..]
                } else {
                    &diagnostics[..1]
                };
                let transaction = set_diagnostics_for(&state, published.to_vec());
                dispatch(&mut state, transaction, &mut transactions);
            } else if step["openPanel"] == true {
                if let Some(transaction) = open_lint_panel(&state) {
                    dispatch(&mut state, transaction, &mut transactions);
                }
                focus = "panel";
            } else if let Some(edit) = step["change"].as_array() {
                let transaction =
                    change(index(&edit[0])..index(&edit[1]), edit[2].as_str().unwrap());
                dispatch(&mut state, transaction, &mut transactions);
            } else {
                assert_eq!(focus, "panel", "{name}");
                let modifiers = step["mod"].as_str();
                let event = KeyEvent::new(
                    step["key"].as_str().unwrap(),
                    KeyModifiers {
                        alt: modifiers == Some("alt"),
                        control: modifiers == Some("control"),
                        meta: modifiers == Some("meta"),
                        shift: modifiers == Some("shift"),
                    },
                );
                let plan = lint_panel_key_action(&state, event);
                assert!(
                    calls.lock().unwrap().is_empty(),
                    "planning ran an action: {name}"
                );
                handled = Some(plan.is_some());
                match plan {
                    Some(LintPanelKeyAction::Select(transaction)) => {
                        dispatch(&mut state, transaction, &mut transactions);
                    }
                    Some(LintPanelKeyAction::FocusEditor) => focus = "editor",
                    Some(LintPanelKeyAction::CloseAndFocusEditor(transaction)) => {
                        dispatch(&mut state, transaction, &mut transactions);
                        focus = "editor";
                    }
                    Some(LintPanelKeyAction::RunAction { diagnostic, index }) => {
                        let transaction = run_action(&state, &diagnostic, index).unwrap().unwrap();
                        dispatch(&mut state, transaction, &mut transactions);
                    }
                    Some(LintPanelKeyAction::Keep) | None => {}
                }
            }

            let lint = LintState::get(&state).filter(|lint| lint.panel_open());
            let rows = lint
                .as_ref()
                .map_or_else(Vec::new, |lint| lint.panel_diagnostics());
            let selected = lint
                .as_ref()
                .and_then(|lint| lint.selected())
                .and_then(|selection| {
                    rows.iter()
                        .position(|row| Arc::ptr_eq(row, &selection.diagnostic))
                });
            let entries: Vec<_> = rows
                .iter()
                .map(|row| json!([row.message, lint_panel_action_keys(row).collect::<Vec<_>>()]))
                .collect();
            let selection = state.selection().main();
            let actual = json!({
                "handled": handled, "doc": state.text().as_str(),
                "selection": [selection.anchor(), selection.head()], "open": lint.is_some(), "focus": focus,
                "selected": selected.map_or_else(|| json!(-1), |i| json!(i)),
                "entries": entries, "calls": std::mem::take(&mut *calls.lock().unwrap()),
                "transactions": transactions,
            });
            let mut expected = step.clone();
            let expected = expected.as_object_mut().unwrap();
            for input in ["step", "publish", "openPanel", "key", "mod", "change"] {
                expected.remove(input);
            }
            // Native panel data leaves this placeholder to the renderer.
            if expected["entries"] == json!([["No diagnostics", []]]) {
                expected.insert("entries".into(), json!([]));
            }
            assert_eq!(actual, json!(expected), "{}: {name}", case["name"]);
        }
    }
}

#[test]
fn retained_shortcut_uses_the_live_range_but_cannot_run_on_a_replacement() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut diagnostic = Diagnostic::new(1..3, Severity::Warning, "message");
    let log = calls.clone();
    diagnostic
        .actions
        .push(Action::new("Fix", move |state, range| {
            log.lock().unwrap().push((range.start, range.end));
            let end = state.text().len();
            Ok(change(end..end, "ok"))
        }));
    let mut state = EditorState::new("!aa?");
    let mut event = KeyEvent::new("Φ", KeyModifiers::default());
    event.base_name = Some("f");
    assert!(lint_panel_key_action(&state, event).is_none());
    state
        .update(set_diagnostics_for(&state, vec![diagnostic.clone()]))
        .unwrap();
    assert!(lint_panel_key_action(&state, event).is_none());
    state.update(open_lint_panel(&state).unwrap()).unwrap();
    let Some(LintPanelKeyAction::RunAction {
        diagnostic: original,
        index,
    }) = lint_panel_key_action(&state, event)
    else {
        panic!("expected the current diagnostic's access key");
    };
    assert!(calls.lock().unwrap().is_empty());
    state.update(change(0..0, "𐐀")).unwrap();
    let transaction = run_action(&state, &original, index).unwrap().unwrap();
    assert_eq!(*calls.lock().unwrap(), [(5, 7)]);
    state.update(transaction).unwrap();
    assert_eq!(state.text().as_str(), "𐐀!aa?ok");
    assert!(Arc::ptr_eq(
        &LintState::get(&state)
            .unwrap()
            .selected()
            .unwrap()
            .diagnostic,
        &original,
    ));

    diagnostic.range = 5..7;
    state
        .update(set_diagnostics_for(&state, vec![diagnostic]))
        .unwrap();
    assert!(run_action(&state, &original, index).unwrap().is_none());
    assert_eq!(*calls.lock().unwrap(), [(5, 7)]);
}
