//! Replay the pinned gutter tooltip lifetime, not pointer timing or layout.

use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditError, EditorSelection, EditorState, Extension,
    Transaction,
    lint::{
        Diagnostic, LintConfig, LintGutterConfig, Severity, active_lint_gutter_tooltip,
        close_lint_gutter_tooltip, lint_gutter, lint_gutter_tooltip_at, linter,
        open_lint_gutter_tooltip, set_diagnostics_for,
    },
};
use serde_json::{Value, json};

fn byte_at(text: &str, mut units: usize) -> usize {
    for (pos, ch) in text.char_indices() {
        if units == 0 {
            return pos;
        }
        units = units.checked_sub(ch.len_utf16()).unwrap();
    }
    assert_eq!(units, 0);
    text.len()
}

fn diagnostics(from: usize, message: &str) -> Vec<Diagnostic> {
    vec![
        Diagnostic::new(from..from + 3, Severity::Warning, message),
        Diagnostic::new(from..from + 1, Severity::Error, "hidden"),
    ]
}

fn replay(name: &str) {
    let case = include_str!("fixtures/lint_gutter_tooltip_lifetime.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|case| case["name"] == name)
        .unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let configure = |kind: &str| {
        if kind == "default" {
            return Extension::default();
        }
        let kind = kind.to_owned();
        let calls = calls.clone();
        linter(
            None,
            LintConfig {
                hide_on: Some(Arc::new(move |update, range| {
                    let old = update.start().text().as_str();
                    calls.lock().unwrap().push(json!([
                        kind,
                        old[..range.start].encode_utf16().count(),
                        old[..range.end].encode_utf16().count(),
                        old,
                    ]));
                    Some(kind == "hide")
                })),
                ..Default::default()
            },
        )
    };
    let policy = Compartment::new();
    let mut state = EditorState::with_extensions(
        case["source"].as_str().unwrap(),
        Extension::group([
            lint_gutter(LintGutterConfig {
                tooltip_filter: Some(Arc::new(|mut list, _| {
                    list.retain(|d| d.message != "hidden");
                    list
                })),
                ..Default::default()
            }),
            policy.of(configure(case["policy"].as_str().unwrap())),
        ]),
    )
    .unwrap();
    let from = state.text().line(2).unwrap().range.start;
    state
        .update(set_diagnostics_for(&state, diagnostics(from, "original")))
        .unwrap();

    for output in case["outputs"].as_array().unwrap() {
        let step = output["step"].as_array().unwrap();
        let command = step[0].as_str().unwrap();
        let to_byte = |v: &Value| byte_at(state.text().as_str(), v.as_u64().unwrap() as usize);
        let txn = match command {
            "open" => {
                let pos = state.text().line(2).unwrap().range.start;
                let plan = lint_gutter_tooltip_at(&state, pos).unwrap().unwrap();
                open_lint_gutter_tooltip(&state, pos, plan)
                    .unwrap()
                    .unwrap()
            }
            "select" => {
                let pos = to_byte(&step[1]);
                Transaction::default().with_selection(EditorSelection::single(pos, pos))
            }
            "publish" => {
                let pos = state.text().line(2).unwrap().range.start;
                set_diagnostics_for(&state, diagnostics(pos, "replacement"))
            }
            "edit" | "publish-and-edit" => {
                let insert = step[3].as_str().unwrap();
                let range = to_byte(&step[1])..to_byte(&step[2]);
                let txn = Transaction::new(ChangeSet::single(Change::new(range, insert)).unwrap());
                if command == "publish-and-edit" {
                    let pos = state.text().line(2).unwrap().range.start + insert.len();
                    let publication = set_diagnostics_for(&state, diagnostics(pos, "combined"));
                    txn.with_effects(publication.effects().iter().cloned())
                } else {
                    txn
                }
            }
            "configure" => Transaction::default()
                .with_effects([policy.reconfigure(configure(step[1].as_str().unwrap()))]),
            "exit" => close_lint_gutter_tooltip(&state).unwrap(),
            _ => panic!("unknown step: {step:?}"),
        };
        state.update(txn).unwrap();
        let text = state.text().as_str();
        let tip = active_lint_gutter_tooltip(&state).map(|tip| {
            let messages: Vec<_> = tip.plan.diagnostics.iter().map(|d| &d.message).collect();
            json!({"pos": text[..tip.position].encode_utf16().count(), "messages": messages})
        });
        assert_eq!(json!(text), output["text"], "{name}: {step:?}");
        assert_eq!(json!(tip), output["tip"], "{name}: {step:?}");
        assert_eq!(
            json!(std::mem::take(&mut *calls.lock().unwrap())),
            output["calls"],
            "{name}: {step:?}"
        );
    }
}

#[test]
fn keeps_the_open_list_until_a_touch_or_combined_publication() {
    replay("default policy");
}

#[test]
fn keep_override_maps_with_before_association() {
    replay("keep override");
}

#[test]
fn uses_the_current_hide_policy_only_for_document_changes() {
    replay("new hide policy");
}

#[test]
fn requires_valid_utf8_and_clears_on_gutter_removal() {
    let gutter = Compartment::new();
    let mut state =
        EditorState::with_extensions("🦀abc", gutter.of(lint_gutter(LintGutterConfig::default())))
            .unwrap();
    state
        .update(set_diagnostics_for(&state, diagnostics(4, "original")))
        .unwrap();
    let plan = lint_gutter_tooltip_at(&state, 0).unwrap().unwrap();
    assert_eq!(
        open_lint_gutter_tooltip(&state, 1, plan.clone()).unwrap_err(),
        EditError::InvalidRange
    );
    state
        .update(
            open_lint_gutter_tooltip(&state, 0, plan.clone())
                .unwrap()
                .unwrap(),
        )
        .unwrap();
    assert!(active_lint_gutter_tooltip(&state).is_some());
    state
        .update(Transaction::default().with_effects([gutter.reconfigure(Extension::default())]))
        .unwrap();
    assert!(active_lint_gutter_tooltip(&state).is_none());
    assert!(open_lint_gutter_tooltip(&state, 0, plan).unwrap().is_none());
}
