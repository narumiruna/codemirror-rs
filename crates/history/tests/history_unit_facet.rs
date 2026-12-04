//! Replay against SHA-512-pinned Commands 6.11.2 and State 6.7.6.
//! Regenerate with `node crates/history/tests/fixtures/history_unit_facet.mjs <local-archive-root>`.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

use codemirror_history::utf16::{
    HISTORY_CONFIG, History, HistoryConfig, JoinToEvent, UpdateMetadata, history,
};
use codemirror_state::{
    ConfigurationError, EditError, HistoryIsolation, Precedence, Transaction,
    utf16::{
        Change, ChangeSet, ChangeSpec, Compartment, EditorSelection, EditorState, Extension,
        StateConfig, Text, TextInput, TransactionChanges, TransactionExtension, TransactionSpec,
    },
};
use serde_json::{Value, json, value::RawValue};

fn replay_case(case: &Value) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let callback = |id| -> Arc<JoinToEvent> {
        let calls = calls.clone();
        Arc::new(move |ctx, adjacent| {
            calls.lock().unwrap().push(json!({
                "id": id, "event": ctx.metadata.user_event, "adjacent": adjacent,
                "time": ctx.metadata.time, "start": ctx.start.text().len(),
                "result": ctx.transaction.state.text().len(), "changes": ctx.plan.changes.to_json(),
            }));
            Ok(matches!(
                (id, ctx.metadata.user_event),
                ("b", Some("input.type.b")) | ("c", Some("input.type.c"))
            ))
        })
    };
    let (a, b, c, last) = (
        callback("a"),
        callback("b"),
        callback("c"),
        callback("last"),
    );
    let join = |join_to_event| HistoryConfig {
        join_to_event: Some(join_to_event),
        ..HistoryConfig::default()
    };
    let depth = |min_depth| {
        history(HistoryConfig {
            min_depth: Some(min_depth),
            ..HistoryConfig::default()
        })
    };
    let duplicate = history(join(a.clone()));
    let default = history(HistoryConfig::default());
    let presets = BTreeMap::from([
        (
            "ordered",
            Extension::group([
                history(HistoryConfig {
                    new_group_delay: Some(900),
                    ..join(a.clone())
                }),
                history(HistoryConfig {
                    new_group_delay: Some(800),
                    ..HistoryConfig::default()
                }),
                history(join(b.clone())),
                duplicate.clone(),
                duplicate.clone().with_precedence(Precedence::High),
                duplicate,
                history(join(a.clone())),
                history(join(c)),
                history(join(last)),
            ]),
        ),
        ("default", default.clone()),
        ("absent", Extension::default()),
        (
            "dynamic",
            HISTORY_CONFIG.compute_many(
                |deps| deps.document(),
                move |state| {
                    Ok(if !state.text().len().is_multiple_of(2) {
                        vec![join(a.clone()), join(b.clone())]
                    } else {
                        Vec::new()
                    })
                },
            ),
        ),
        ("large", Extension::group([depth(40), depth(0)])),
        ("small", Extension::group([depth(0), depth(2), default])),
    ]);
    let slot = Compartment::new();
    let replay_depth = case["replayDepth"] == true;
    let small = presets["small"].clone();
    let extender = Extension::from(StateConfig::default().with_transaction_extender({
        let slot = slot.clone();
        move |start, plan| {
            if replay_depth
                && ((plan.is_user_event("undo") && start.text().len() == 26)
                    || (plan.is_user_event("redo") && start.text().len() == 25))
            {
                TransactionExtension {
                    effects: vec![slot.reconfigure(small.clone())],
                    ..TransactionExtension::default()
                }
            } else {
                TransactionExtension::default()
            }
        }
    }));
    let make_state = |doc: TextInput<'_>, selection, preset: &str| {
        EditorState::new_with_extensions(
            doc,
            selection,
            Extension::group([slot.of(presets[preset].clone()), extender.clone()]),
        )
        .unwrap()
    };
    let mut recorder = History::new(make_state(
        TextInput::Units(&[0xd83d, 0xde00]),
        EditorSelection::single(1, 1),
        case["preset"].as_str().unwrap(),
    ));
    for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
        let op = &step["op"];
        let replay = if let Some(command) = op.as_str() {
            match command {
                "undo" => recorder.undo(),
                "redo" => recorder.redo(),
                _ => panic!("unknown command {command}"),
            }
            .unwrap()
        } else if let Some(preset) = op["restore"].as_str() {
            let field = recorder.to_json();
            let state = make_state(
                TextInput::Text(recorder.state().text()),
                recorder.state().selection().clone(),
                preset,
            );
            recorder = History::from_json(state, &field).unwrap();
            assert_eq!(recorder.to_json(), field);
            None
        } else {
            let edits = op["at"]
                .as_u64()
                .map(|pos| ChangeSpec {
                    range: usize::try_from(pos).unwrap()..usize::try_from(pos).unwrap(),
                    insert: TextInput::Units(&[0xd83d]),
                })
                .into_iter()
                .collect::<Vec<_>>();
            let selection = op["select"].as_u64().map(|pos| {
                let pos = usize::try_from(pos).unwrap();
                EditorSelection::single(pos, pos)
            });
            let effects = op["configure"]
                .as_str()
                .map(|preset| slot.reconfigure(presets[preset].clone()));
            let annotations = [
                Transaction::time_annotation().of(op["time"].as_u64().unwrap()),
                Transaction::add_to_history_annotation().of(op["record"].as_bool().unwrap_or(true)),
            ];
            recorder
                .dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&edits)),
                    selection: selection.as_ref(),
                    user_event: op["event"]
                        .as_str()
                        .or(selection.as_ref().map(|_| "select.pointer")),
                    annotations: &annotations,
                    effects: effects.as_slice(),
                    ..TransactionSpec::default()
                }])
                .unwrap();
            None
        };
        let field = recorder.to_json();
        let branches: BTreeMap<String, Vec<&RawValue>> = serde_json::from_str(&field).unwrap();
        let mut actual = json!({
            "op": op, "replay": replay.as_ref().map(ChangeSet::to_json),
            "calls": std::mem::take(&mut *calls.lock().unwrap()), "doc": recorder.state().text().to_units(),
            "selection": serde_json::from_str::<Value>(&recorder.state().selection().to_json()).unwrap(),
            "depth": [recorder.undo_depth(), recorder.redo_depth()],
            "branches": [branches["done"].len(), branches["undone"].len()],
        });
        if step.get("history").is_some() {
            actual["history"] = json!(field);
        }
        assert_eq!(&actual, step, "{}: step {}", case["name"], i + 1);
    }
}

#[test]
fn typed_policy_matches_pinned_commands() {
    for row in include_str!("fixtures/history_unit_facet.jsonl").lines() {
        replay_case(&serde_json::from_str(row).unwrap());
    }
}

fn empty_state(extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn append(state: &EditorState) -> ChangeSet {
    let len = state.text().len();
    ChangeSet::of(
        len,
        [Change::new(
            len..len,
            Text::from_lines(&[&[0xd83d]]).unwrap(),
        )],
    )
    .unwrap()
}

#[test]
fn an_empty_input_overlays_all_setters_and_a_removed_provider_reveals_them() {
    let slot = Compartment::new();
    let mut recorder = History::new(empty_state(slot.of(history(HistoryConfig::default()))));
    let calls = Arc::new(AtomicUsize::new(0));
    recorder.set_min_depth(0);
    recorder.set_new_group_delay(2);
    recorder.set_join_to_event({
        let calls = calls.clone();
        move |_, _, adjacent| adjacent && calls.fetch_add(1, Relaxed) != 0
    });
    let apply = |recorder: &mut History, time, user_event, effects: &[_]| {
        recorder
            .dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&append(recorder.state()))),
                annotations: &[Transaction::time_annotation().of(time)],
                user_event: Some(user_event),
                effects,
                ..TransactionSpec::default()
            }])
            .unwrap();
    };
    for time in 1000..1021 {
        apply(&mut recorder, time, "input.paste", &[]);
    }
    assert_eq!(recorder.undo_depth(), 21);
    apply(&mut recorder, 1270, "input.type", &[]);
    assert_eq!(recorder.undo_depth(), 21);
    assert_eq!(calls.load(Relaxed), 0);

    apply(
        &mut recorder,
        1271,
        "input.type",
        &[slot.reconfigure(Extension::default())],
    );
    assert_eq!(recorder.undo_depth(), 2);
    assert_eq!(calls.load(Relaxed), 1);
    apply(&mut recorder, 1273, "input.type", &[]);
    assert_eq!(recorder.undo_depth(), 3);
    assert_eq!(calls.load(Relaxed), 1);
    apply(&mut recorder, 1274, "input.type", &[]);
    assert_eq!(recorder.undo_depth(), 3);
    assert_eq!(calls.load(Relaxed), 2);
}

#[test]
fn a_checked_join_error_aborts_composition_and_keeps_the_grouping_clock() {
    let join = history(HistoryConfig {
        join_to_event: Some(Arc::new(|ctx, adjacent| {
            assert!(adjacent);
            assert_eq!(ctx.plan.changes.length(), ctx.start.text().len());
            assert_eq!(
                ctx.transaction.state.text().len(),
                ctx.start.text().len() + 1
            );
            assert_eq!(ctx.plan.annotation(Transaction::time_annotation()), None);
            match ctx.metadata.user_event {
                Some("input.type.compose") => Err(EditError::InvalidRange),
                Some("input.type") => Ok(true),
                event => panic!("unexpected callback for {event:?}"),
            }
        })),
        ..HistoryConfig::default()
    });
    let later = history(HistoryConfig {
        join_to_event: Some(Arc::new(|_, _| panic!("must stop after error or true"))),
        ..HistoryConfig::default()
    });
    let mut recorder = History::new(empty_state(Extension::group([join, later])));
    let apply = |recorder: &mut History, time, user_event, isolation| {
        recorder.update_with_metadata(
            &append(recorder.state()),
            None,
            true,
            UpdateMetadata {
                time: Some(time),
                user_event: Some(user_event),
                isolation,
            },
        )
    };
    apply(&mut recorder, 400, "input.paste", None).unwrap();
    let before = recorder.state().clone();
    let field = recorder.to_json();
    assert_eq!(
        apply(
            &mut recorder,
            1,
            "input.type.compose",
            Some(HistoryIsolation::Before)
        ),
        Err(EditError::InvalidRange)
    );
    assert_eq!(recorder.to_json(), field);
    assert!(recorder.state().same_snapshot(&before));
    apply(&mut recorder, 600, "input.type", None).unwrap();
    assert_eq!(recorder.undo_depth(), 1);
    assert_eq!(recorder.state().text().to_units(), [0xd83d, 0xd83d]);
}

#[test]
fn a_dynamic_provider_error_rejects_result_states_without_popping_either_branch() {
    let reject_len = Arc::new(AtomicUsize::new(usize::MAX));
    let dynamic = HISTORY_CONFIG.compute(|deps| deps.document(), {
        let reject_len = reject_len.clone();
        move |state| {
            if state.text().len() == reject_len.load(Relaxed) {
                return Err(ConfigurationError::InvalidFieldData);
            }
            Ok(HistoryConfig::default())
        }
    });
    let mut recorder = History::new(empty_state(dynamic));
    for _ in 0..2 {
        recorder
            .update(&append(recorder.state()), None, true)
            .unwrap();
    }
    recorder.undo().unwrap().unwrap();
    let before = recorder.state().clone();
    let field = recorder.to_json();
    let error = EditError::Configuration(ConfigurationError::InvalidFieldData);
    reject_len.store(0, Relaxed);
    assert_eq!(recorder.undo(), Err(error));
    reject_len.store(2, Relaxed);
    assert_eq!(recorder.redo(), Err(error));
    assert_eq!(
        recorder.update(&append(recorder.state()), None, false),
        Err(error)
    );
    assert_eq!(recorder.to_json(), field);
    assert!(recorder.state().same_snapshot(&before));
    reject_len.store(usize::MAX, Relaxed);
    recorder.redo().unwrap().unwrap();
    assert_eq!(recorder.undo_depth(), 2);
}
