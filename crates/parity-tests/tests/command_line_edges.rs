//! Stock line keys with blocked edge blocks and non-normalized wire selections.
use codemirror_rs::{
    EditError, Transaction, TransactionCoordinates,
    commands::bindings::default_keymap,
    utf16::{
        CHANGE_FILTER, CandidateFilterResult, Change, ChangeFilter, ChangePermission, ChangeSet,
        EditorSelection, EditorState, Extension, StateConfig, Text, TextInput, TransactionPlan,
        command_keys::{CommandKeyDispatcher, CommandKeyError},
        commands::history,
        history::history_field_json,
        numeric,
        view::{
            EditorView,
            keymap::{KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
        },
    },
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const DOC: &str = "ab\ncd\nef\ngh\nij";
fn data(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap()
}
fn trace(at: &str, p: &TransactionPlan) -> Value {
    let selection = if let Some(s) = &p.selection {
        numeric::EditorSelection::from(s)
    } else {
        p.pending_selection.as_ref().unwrap().as_numeric().clone()
    };
    json!([
        at,
        data(&p.changes.to_json()),
        data(&selection.to_json().unwrap()),
        selection.main().is_some(),
        p.annotation(Transaction::user_event_annotation()),
        p.scroll_into_view
    ])
}
#[test]
fn stock_line_keys_expose_the_proposal_before_checked_adoption() {
    for line in
        include_str!("../../commands/tests/fixtures/projected_motion/line_edges.jsonl").lines()
    {
        let row = data(line);
        let hooks = Arc::new(Mutex::new(Vec::new()));
        let change_filter = hooks.clone();
        let deny = row["deny"] == true;
        let filter = hooks.clone();
        let extend = hooks.clone();
        let replace = row["replace"] == true;
        let config = StateConfig::new(&[], true)
            .with_candidate_filter(move |tr| {
                filter.lock().unwrap().push(trace("filter", tr.plan()));
                if !replace {
                    return Ok(CandidateFilterResult::Keep);
                }
                let mut plan = TransactionPlan::new(ChangeSet::of(
                    tr.start().text().len(),
                    [Change::new(0..0, Text::from_units(&[33])?)],
                )?);
                plan.selection = Some(EditorSelection::single(1, 1));
                plan.annotations
                    .push(Transaction::user_event_annotation().of("repair".into()));
                Ok(CandidateFilterResult::Specs(vec![(
                    TransactionCoordinates::Original,
                    plan,
                )]))
            })
            .with_transaction_extender(move |_, plan| {
                extend.lock().unwrap().push(trace("extend", plan));
                Default::default()
            });
        let ext = Extension::group([
            history(Default::default()),
            config.into(),
            keymap_input(default_keymap()),
            CHANGE_FILTER.of(ChangeFilter::new(move |candidate| {
                if deny {
                    change_filter
                        .lock()
                        .unwrap()
                        .push(trace("deny", candidate.plan()));
                    Ok(ChangePermission::Reject)
                } else {
                    Ok(ChangePermission::Allow)
                }
            })),
        ]);
        let start = if row["crossed"] == true {
            let r = &row["selection"]["ranges"][0];
            EditorState::new_with_extensions(
                TextInput::Units(&DOC.encode_utf16().collect::<Vec<_>>()),
                EditorSelection::new(
                    vec![EditorSelection::undirectional_range(
                        r["anchor"].as_u64().unwrap() as usize,
                        r["head"].as_u64().unwrap() as usize,
                    )],
                    0,
                )
                .unwrap(),
                ext,
            )
            .unwrap()
        } else {
            EditorState::from_json_with_extensions(
                &json!({"doc":DOC,"selection":row["selection"]}).to_string(),
                ext,
                &[],
            )
            .unwrap()
        };
        let mut view = EditorView::new(start.clone());
        let event = KeyEvent::new(
            if row["direction"] == "Up" {
                "ArrowUp"
            } else {
                "ArrowDown"
            },
            KeyModifiers {
                alt: true,
                shift: row["copy"] == true,
                ..Default::default()
            },
        );
        let result = CommandKeyDispatcher::new(KeyPlatform::Linux).dispatch(
            &mut view,
            "editor",
            event,
            Duration::from_secs(1),
            Default::default(),
        );
        let reference = row["traces"].as_array().unwrap();
        let expected: Vec<_> = reference
            .iter()
            .filter(|t| t[0] != "dispatch")
            .cloned()
            .collect();
        assert_eq!(*hooks.lock().unwrap(), expected, "{line}");
        let saved = data(
            &view
                .state()
                .to_json_with_fields(&[history_field_json("history")])
                .unwrap(),
        );
        let negative_endpoint = row["after"]["selection"]["ranges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| {
                ["anchor", "head"]
                    .iter()
                    .any(|&key| r[key].as_i64().unwrap() < 0)
            });
        if negative_endpoint {
            // The browser installed a negative endpoint from an unordered import.
            // The checked host must not claim it published that result.
            assert!(matches!(
                result,
                Err(CommandKeyError::Command {
                    error: EditError::InvalidSelection,
                    ..
                })
            ));
            assert!(view.state().same_snapshot(&start));
        } else {
            if let Some(want) = row["result"].as_bool() {
                let key = result.unwrap();
                assert_eq!(key.key.handled, want, "{line}");
                assert_eq!(key.command.is_some(), want, "{line}");
                assert_eq!(key.update.is_some(), want, "{line}");
                if let Some(update) = key.update {
                    let [step] = update.transactions() else {
                        panic!("expected one dispatch")
                    };
                    let tr = step.transaction();
                    assert!(step.selection_set());
                    assert_eq!(
                        json!([
                            "dispatch",
                            data(&step.changes().to_json()),
                            data(&tr.state.selection().to_json()),
                            true,
                            tr.annotation(Transaction::user_event_annotation()),
                            tr.scroll_into_view
                        ]),
                        *reference.last().unwrap(),
                        "{line}"
                    );
                }
            } else {
                assert!(
                    matches!(
                        result,
                        Err(CommandKeyError::Command {
                            error: EditError::InvalidSelection,
                            ..
                        })
                    ),
                    "{line}: {result:?}"
                );
                assert!(view.state().same_snapshot(&start));
            }
            assert_eq!(saved, row["after"], "{line}");
        }
        hooks.lock().unwrap().clear();
        let mut number = codemirror_rs::utf16::view::numeric::EditorView::new((&start).into());
        let outcome = CommandKeyDispatcher::new(KeyPlatform::Linux).dispatch_number(
            &mut number,
            "editor",
            event,
            Duration::from_secs(1),
            Default::default(),
        );
        assert_eq!(*hooks.lock().unwrap(), expected, "Number hooks: {line}");
        if let Some(want) = row["result"].as_bool() {
            assert_eq!(outcome.unwrap().key.handled, want, "{line}");
        } else {
            assert!(outcome.is_err(), "{line}");
        }
        assert_eq!(
            data(
                &number
                    .state()
                    .to_json_with_fields(&[history_field_json("history")])
                    .unwrap()
            ),
            row["after"],
            "Number host: {line}"
        );
    }
}
