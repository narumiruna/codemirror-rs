//! Installed field against SHA-512-pinned Commands 6.11.2 and State 6.7.6.
//! Regenerate with `node crates/history/tests/fixtures/installed_history.mjs <archives>`.

use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

use codemirror_history::utf16::{
    HISTORY_FIELD, History, INVERTED_EFFECTS, InstalledHistory, InstalledHistoryConfig,
    history_field_json, installed_history, redo, redo_selection, undo, undo_selection,
};
use codemirror_state::{
    AnnotationType, ConfigurationError, EditError, HistoryIsolation,
    Transaction as ByteTransaction, TransactionCoordinates,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, EditorSelection, EditorState, Extension, Facet,
        PreparedTransaction, StateConfig, StateEffectType, StateField, StateFieldOptions, Text,
        TextInput, TransactionExtension, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn raw_case(name: &str) -> &'static str {
    let prefix = format!(r#"{{"case":"{name}","#);
    include_str!("fixtures/installed_history.jsonl")
        .lines()
        .find(|line| line.starts_with(&prefix))
        .unwrap()
}

fn check(name: &str, mut actual: Value) {
    actual["case"] = name.into();
    assert_eq!(
        actual,
        serde_json::from_str::<Value>(raw_case(name)).unwrap()
    );
}

fn installed() -> Extension {
    installed_history(InstalledHistoryConfig::default())
}

fn state(units: &[u16], head: usize, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(units),
        EditorSelection::single(head, head),
        extension,
    )
    .unwrap()
}

fn field(state: &EditorState) -> Arc<InstalledHistory> {
    state.field(&HISTORY_FIELD).unwrap().unwrap()
}

fn depths(state: &EditorState) -> [usize; 2] {
    [
        codemirror_history::utf16::undo_depth(state).unwrap(),
        codemirror_history::utf16::redo_depth(state).unwrap(),
    ]
}

fn changes(state: &EditorState, from: usize, to: usize, insert: &[u16]) -> ChangeSet {
    ChangeSet::of(
        state.text().len(),
        [Change::new(from..to, Text::from_lines(&[insert]).unwrap())],
    )
    .unwrap()
}

fn timed(changes: ChangeSet, time: u64) -> TransactionPlan {
    let mut plan = TransactionPlan::new(changes);
    plan.annotations
        .push(ByteTransaction::time_annotation().of(time));
    plan
}

fn edit(state: &EditorState, from: usize, to: usize, insert: &[u16], time: u64) -> EditorState {
    let plan = timed(changes(state, from, to, insert), time);
    state
        .prepare_transaction(&[plan.as_spec()])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

fn select(state: &EditorState, position: usize, time: u64, event: Option<&str>) -> EditorState {
    let plan = timed(ChangeSet::of(state.text().len(), []).unwrap(), time);
    state
        .prepare_transaction(&[codemirror_state::utf16::TransactionSpec {
            selection: Some(&EditorSelection::single(position, position)),
            user_event: event,
            ..plan.as_spec()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

#[test]
fn unchanged_transactions_share_the_previous_history_field() {
    let mut current = edit(&state(&[], 0, installed()), 0, 0, &[97], 500);
    let effect = StateEffectType::<()>::new();
    let mut steps = Vec::new();
    for index in 0..5 {
        let mut plan = TransactionPlan::new(ChangeSet::of(current.text().len(), []).unwrap());
        match index {
            0 => plan.scroll_into_view = true,
            1 => plan.effects.push(effect.of(())),
            2 => plan
                .annotations
                .push(ByteTransaction::add_to_history_annotation().of(false)),
            3 | 4 => plan
                .annotations
                .push(ByteTransaction::history_isolation_annotation().of(HistoryIsolation::Before)),
            _ => unreachable!(),
        }
        let next = plan.apply(&current).unwrap().state;
        let same = Arc::ptr_eq(&field(&current), &field(&next));
        let [undo, redo] = depths(&next);
        steps.push(json!([same, undo, redo]));
        current = next;
    }
    check("retained-field-identity", json!({"steps": steps}));
}

#[test]
fn dependent_before_history_reads_same_accepted_value_as_hooks_and_apply() {
    let field_calls = Arc::new(AtomicUsize::new(0));
    let inverter_calls = Arc::new(AtomicUsize::new(0));
    let dependent = StateField::new(|_| Ok(0), {
        let field_calls = field_calls.clone();
        move |_, tr| {
            field_calls.fetch_add(1, Relaxed);
            Ok(tr.state().field(&HISTORY_FIELD)?.unwrap().undo_depth())
        }
    });
    let dep = dependent.reader();
    let depth = Facet::<usize, usize>::define(|xs| xs.first().map_or(0, |x| **x), |_| {});
    let depth_reader = depth.reader();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let read = {
        let seen = seen.clone();
        move |p: &PreparedTransaction<'_>| {
            let state = p.state()?;
            seen.lock().unwrap().push((
                state.clone(),
                *state.field(&dep)?.unwrap(),
                *state.facet(&depth_reader)?,
            ));
            Ok::<_, EditError>(())
        }
    };
    let cfg = StateConfig::default()
        .with_candidate_filter({
            let read = read.clone();
            move |p| {
                read(p)?;
                Ok(CandidateFilterResult::Keep)
            }
        })
        .with_optional_candidate_extender(move |p| {
            read(p)?;
            Ok(None)
        });
    let start = state(
        &[0xd800],
        0,
        Extension::group([
            (&dependent).into(),
            depth.from_field(dep, |v| *v),
            installed(),
            INVERTED_EFFECTS.of(Arc::new({
                let inverter_calls = inverter_calls.clone();
                move |_| {
                    inverter_calls.fetch_add(1, Relaxed);
                    Ok(vec![])
                }
            })),
            cfg.into(),
        ]),
    );
    let end = edit(&start, 1, 1, &[0xdc00], 500);
    assert_eq!(*end.field(&dep).unwrap().unwrap(), field(&end).undo_depth());
    assert_eq!(*end.facet(&depth).unwrap(), field(&end).undo_depth());
    let observed: Vec<_> = seen
        .lock()
        .unwrap()
        .drain(..)
        .map(|(s, d, f)| json!([s.same_snapshot(&end), d, f]))
        .collect();
    check(
        "dependent-before-history",
        json!({
            "depths": [field(&start).undo_depth(), field(&end).undo_depth()], "seen": observed,
            "fieldCalls": field_calls.load(Relaxed), "inverterCalls": inverter_calls.load(Relaxed),
        }),
    );
}

#[test]
fn each_distinct_evaluated_candidate_has_its_own_field_value() {
    let discarded = Arc::new(OnceLock::new());
    let trace = Arc::new(Mutex::new(Vec::new()));
    let cfg = StateConfig::default().with_candidate_filter({
        let discarded = discarded.clone();
        move |p| {
            discarded.set(p.state()?.clone()).unwrap();
            Ok(CandidateFilterResult::Specs(vec![(
                TransactionCoordinates::Original,
                timed(changes(p.start(), 0, 0, &[121]), 510),
            )]))
        }
    });
    let start = state(
        &[],
        0,
        Extension::group([
            installed(),
            cfg.into(),
            INVERTED_EFFECTS.of(Arc::new({
                let trace = trace.clone();
                move |tr| {
                    trace
                        .lock()
                        .unwrap()
                        .push(String::from_utf16(&tr.state().text().to_units()).unwrap());
                    Ok(vec![])
                }
            })),
        ]),
    );
    let end = edit(&start, 0, 0, &[120], 500);
    let discarded = discarded.get().unwrap();
    assert_eq!(depths(&start), [0, 0]);
    check(
        "replacement-candidate",
        json!({
            "trace": *trace.lock().unwrap(), "depths": [field(discarded).undo_depth(), field(&end).undo_depth()],
            "same": discarded.same_snapshot(&end),
        }),
    );
}

#[test]
fn install_replay_and_remove_use_start_inverters_and_accepted_effects() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let flip = StateEffectType::new();
    let inverter = |name| {
        let trace = trace.clone();
        let flip = flip.clone();
        INVERTED_EFFECTS.of(Arc::new(move |tr| {
            let doc = String::from_utf16(&tr.state().text().to_units()).unwrap();
            let seen = tr
                .transaction()
                .effects
                .iter()
                .any(|e| e.get(&flip).is_some());
            trace.lock().unwrap().push(format!("{name}:{doc}:{seen}"));
            Ok(vec![flip.of(())])
        }))
    };
    let start = state(&[], 0, inverter("old"));
    let mut install = timed(changes(&start, 0, 0, &[97]), 500);
    install
        .effects
        .push(Extension::group([installed(), inverter("new")]).reconfigure());
    let end = install.apply(&start).unwrap().state;
    let replay = undo(&end).unwrap().unwrap().apply().unwrap();
    assert!(replay.effects.iter().any(|e| e.get(&flip).is_some()));
    assert!(replay.state.text().is_empty());
    let mut remove = timed(changes(&end, 1, 1, &[98]), 750);
    remove.effects.push(Extension::default().reconfigure());
    let removed = remove.apply(&end).unwrap().state;
    assert!(start.field(&HISTORY_FIELD).unwrap().is_none());
    assert_eq!(depths(&end), [1, 0]);
    check(
        "install-remove-start-inverter",
        json!({
            "trace": *trace.lock().unwrap(), "depths": [field(&end).undo_depth(), field(&replay.state).redo_depth()],
            "removed": removed.field(&HISTORY_FIELD).unwrap().is_none(),
        }),
    );
}

#[test]
fn borrowed_join_can_read_unrelated_result_values_but_not_itself() {
    for back_edge in [false, true] {
        let ordinary = StateField::new(|_| Ok(0), |_, tr| Ok(tr.state().text().len()));
        let lengths = Facet::<usize, usize>::define(|xs| xs.first().map_or(0, |x| **x), |_| {});
        let length = lengths.reader();
        let config = InstalledHistoryConfig {
            join_to_event: Some(Arc::new(move |tr, adjacent| {
                assert_eq!(*tr.state().facet(&length)?, 2);
                if back_edge {
                    tr.state().field(&HISTORY_FIELD)?;
                }
                Ok(adjacent)
            })),
            ..InstalledHistoryConfig::default()
        };
        let start = state(
            &[],
            0,
            Extension::group([
                installed_history(config),
                lengths.from_field(ordinary.reader(), |n| *n),
                (&ordinary).into(),
            ]),
        );
        let a = edit(&start, 0, 0, &[97], 600);
        let b = timed(changes(&a, 1, 1, &[98]), 601).apply(&a);
        if back_edge {
            assert_eq!(
                b.unwrap_err(),
                EditError::Configuration(ConfigurationError::DependencyCycle)
            );
        } else {
            assert_eq!(depths(&b.unwrap().state), [1, 0]);
        }
        assert_eq!(a.text().to_units(), [97]);
        assert_eq!(depths(&a), [1, 0]);
    }
}

#[test]
fn selection_replay_marker_retain_drop_and_edit_fallback() {
    for mode in ["retain", "drop", "fallback"] {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let extra = AnnotationType::<&str>::new();
        let cfg = StateConfig::default()
            .with_candidate_filter({
                let trace = trace.clone();
                move |p| {
                    if !p.plan().is_user_event("select.undo") {
                        return Ok(CandidateFilterResult::Keep);
                    }
                    trace.lock().unwrap().push("filter");
                    let replacement = if mode == "retain" {
                        let mut replacement = TransactionPlan::new(changes(p.start(), 0, 1, &[97]));
                        replacement.annotations.clone_from(&p.plan().annotations);
                        replacement
                    } else {
                        let mut replacement =
                            timed(ChangeSet::of(p.start().text().len(), [])?, 800);
                        replacement.selection.clone_from(&p.plan().selection);
                        replacement
                    };
                    Ok(CandidateFilterResult::Specs(vec![(
                        TransactionCoordinates::Original,
                        replacement,
                    )]))
                }
            })
            .with_optional_candidate_extender({
                let trace = trace.clone();
                let extra = extra.clone();
                move |p| {
                    if p.plan().is_user_event("undo") || p.plan().is_user_event("select.undo") {
                        trace.lock().unwrap().push("extender");
                        return Ok(Some(TransactionExtension {
                            annotations: vec![extra.of("extra")],
                            ..TransactionExtension::default()
                        }));
                    }
                    Ok(None)
                }
            });
        let start = state(&[], 0, Extension::group([installed(), cfg.into()]));
        let edited = edit(&start, 0, 0, &[97], 500);
        let source = if mode == "fallback" {
            edited
        } else {
            select(&edited, 1, 750, None)
        };
        let candidate = undo_selection(&source).unwrap().unwrap();
        let accepted = candidate.state().unwrap().clone();
        let tr = candidate.apply().unwrap();
        assert!(accepted.same_snapshot(&tr.state));
        assert_eq!(depths(&source), [1, 0]);
        assert_eq!(field(&source).can_undo_selection(), mode != "fallback");
        let [undo_depth, redo_depth] = depths(&tr.state);
        check(
            &format!("selection-replay-{mode}"),
            json!({
                "actual": [undo_depth, redo_depth, field(&tr.state).can_undo_selection(),
                    tr.scroll_into_view, tr.annotation(&extra)],
                "trace": *trace.lock().unwrap(), "doc": tr.state.text().to_units(),
                "head": tr.state.selection().main().head(), "changed": tr.doc_changed(),
                "extras": tr.annotations.iter().filter(|a| a.get(&extra).is_some()).count(),
            }),
        );
    }
}

#[test]
fn selection_group_round_trip_has_no_edit_events() {
    let mut s = state(&[97, 98, 99], 0, installed());
    s = select(&s, 1, 500, Some("select.pointer"));
    s = select(&s, 2, 501, Some("select.pointer"));
    let mut steps = Vec::new();
    for command in [undo_selection, redo_selection, undo_selection] {
        s = command(&s).unwrap().unwrap().apply().unwrap().state;
        let [undo_depth, redo_depth] = depths(&s);
        steps.push(json!([
            s.selection().main().head(),
            undo_depth,
            redo_depth,
            field(&s).can_undo_selection(),
            field(&s).can_redo_selection()
        ]));
    }
    check("selection-groups", json!({"steps": steps}));
}

#[test]
fn timed_stock_grouping_isolation_and_composition_replay() {
    let mut s = state(&[], 0, installed());
    let mut observations = Vec::new();
    for (from, unit, time, event, isolation) in [
        (0, 97, 500, "input.type", None),
        (1, 98, 501, "input.type", None),
        (2, 99, 1001, "input.type", None),
        (3, 100, 1002, "input.type", Some(HistoryIsolation::Full)),
        (4, 101, 2000, "input.type.compose", None),
    ] {
        let mut plan = timed(changes(&s, from, from, &[unit]), time);
        plan.annotations
            .push(ByteTransaction::user_event_annotation().of(event.to_owned()));
        if let Some(isolation) = isolation {
            plan.annotations
                .push(ByteTransaction::history_isolation_annotation().of(isolation));
        }
        s = plan.apply(&s).unwrap().state;
        observations.push(field(&s).undo_depth());
    }
    let mut replay = Vec::new();
    for command in [undo, undo, undo, redo, redo, redo] {
        s = command(&s).unwrap().unwrap().apply().unwrap().state;
        let [undo_depth, redo_depth] = depths(&s);
        replay.push(json!([
            String::from_utf16(&s.text().to_units()).unwrap(),
            undo_depth,
            redo_depth
        ]));
    }
    check(
        "stock-grouping",
        json!({"observations": observations, "replay": replay}),
    );
}

#[test]
fn installed_wire_preserves_exact_mapped_sections_and_lone_surrogates() {
    let (wire, replay) = raw_case("mapped-wire")
        .split_once(",\"wire\":")
        .unwrap()
        .1
        .split_once(",\"undo\":")
        .unwrap();
    let replay: Value = serde_json::from_str(&format!("{{\"undo\":{replay}")).unwrap();
    let start = state(&[0xd800, 10, 0xdc00], 1, installed());
    let a = edit(&start, 0, 1, &[120], 500);
    let b = edit(&a, 0, 0, &[121], 1100);
    let mut remote = timed(changes(&b, 2, 2, &[33]), 1200);
    remote
        .annotations
        .push(ByteTransaction::add_to_history_annotation().of(false));
    let remote = remote.apply(&b).unwrap().state;
    let undone = undo(&remote).unwrap().unwrap().apply().unwrap().state;
    let fields = [history_field_json("history")];
    let json = undone.to_json_with_fields(&fields).unwrap();
    assert_eq!(
        json.rsplit_once(",\"history\":")
            .unwrap()
            .1
            .strip_suffix('}'),
        Some(wire)
    );
    let restored = EditorState::from_json_with_extensions(&json, installed(), &fields).unwrap();
    assert_eq!(restored.to_json_with_fields(&fields).unwrap(), json);
    for (name, prepared) in [("undo", undo(&restored)), ("redo", redo(&restored))] {
        let result = prepared.unwrap().unwrap().apply().unwrap();
        assert_eq!(json!(result.state.text().to_units()), replay[name]);
    }
}

#[test]
fn lossless_restored_branches_replay_edits_to_either_half_of_crlf() {
    let fields = [history_field_json("history")];
    for row in include_str!("fixtures/history_unit_breaks.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let restore = |wire: &Value| {
            let ext = Extension::group([StateConfig::new(&[10], false).into(), installed()]);
            EditorState::from_json_with_extensions(&wire.to_string(), ext, &fields).unwrap()
        };
        let mut state = restore(&case["wire"]);
        let mut remote = TransactionPlan::new(changes(&state, 2, 3, &[]));
        remote.selection = Some(EditorSelection::single(2, 2));
        remote
            .annotations
            .push(ByteTransaction::add_to_history_annotation().of(false));
        remote
            .annotations
            .push(ByteTransaction::history_isolation_annotation().of(HistoryIsolation::Full));
        state = remote.apply(&state).unwrap().state;
        for step in case["steps"].as_array().unwrap() {
            if let Some(command) = step["command"].as_str() {
                let replay = if command == "undo" {
                    undo(&state)
                } else {
                    redo(&state)
                }
                .unwrap();
                assert_eq!(replay.is_some(), step["handled"]);
                if let Some(tr) = replay {
                    state = tr.apply().unwrap().state;
                }
            }
            let wire = serde_json::from_str::<Value>(&state.to_json_with_fields(&fields).unwrap())
                .unwrap();
            assert_eq!(wire, step["state"]);
            state = restore(&wire);
        }
    }
}

#[test]
fn replay_intent_is_bound_to_exact_source_without_retaining_it() {
    let start = state(&[], 0, installed());
    let edited = edit(&start, 0, 0, &[97], 500);
    let sentinel = StateField::new(|_| Ok(0usize), |_, _| Ok(0usize));
    let mut plan = TransactionPlan::new(ChangeSet::of(1, []).unwrap());
    plan.effects
        .push(Extension::group([installed(), (&sentinel).into()]).reconfigure());
    let source = plan.apply(&edited).unwrap().state;
    let weak_value = Arc::downgrade(&source.field(&sentinel).unwrap().unwrap());
    let alias = source.clone();
    let stolen = undo(&source).unwrap().unwrap().into_plan();
    let accepted = stolen.clone().apply(&alias).unwrap().state;
    let unrelated = stolen.clone().apply(&edited).unwrap().state;
    // The same contents and branch before replay are not the same source.
    assert_eq!(depths(&accepted), [0, 1]);
    assert_eq!(depths(&unrelated), [2, 0]);
    drop((accepted, alias, source));
    assert!(weak_value.upgrade().is_none());
    assert!(!stolen.annotations.is_empty());
}

#[test]
fn raw_plans_are_untimed_and_driver_rejects_installed_snapshots_before_apply() {
    let start = state(&[], 0, installed());
    let a = start
        .update(&changes(&start, 0, 0, &[97]), None)
        .unwrap()
        .state;
    let b = a.update(&changes(&a, 1, 1, &[98]), None).unwrap().state;
    assert_eq!(depths(&b), [2, 0]);

    let mut driver = History::new(b.clone());
    let notifies = Arc::new(AtomicUsize::new(0));
    let published = StateField::define(
        |_| Ok(()),
        |_, _| Ok(()),
        StateFieldOptions::default().after_update({
            let notifies = notifies.clone();
            move |_, _, _, _| {
                notifies.fetch_add(1, Relaxed);
                Ok(())
            }
        }),
    );
    let install = Extension::group([installed(), (&published).into()]).reconfigure();
    let install_error = EditError::Configuration(ConfigurationError::InvalidFieldData);
    let mut remove = timed(changes(&b, 2, 2, &[99]), 1000);
    remove.effects.push(Extension::default().reconfigure());
    assert_eq!(driver.apply_resolved(remove).unwrap_err(), install_error);
    assert_eq!(driver.undo().unwrap_err(), install_error);
    assert!(driver.state().same_snapshot(&b));
    assert!(History::from_json(b, r#"{"done":[],"undone":[]}"#).is_err());

    let plain = state(&[], 0, Extension::default());
    let mut driver = History::new(plain.clone());
    let mut plan = timed(changes(&plain, 0, 0, &[97]), 500);
    plan.effects.push(install);
    assert_eq!(
        driver.dispatch(&[plan.as_spec()]).unwrap_err(),
        install_error
    );
    assert_eq!(
        driver
            .apply_prepared(plan.clone().prepare(&plain))
            .unwrap_err(),
        install_error
    );
    assert_eq!(driver.apply_resolved(plan).unwrap_err(), install_error);
    assert_eq!(notifies.load(Relaxed), 0);
    assert!(driver.state().same_snapshot(&plain));
    assert_eq!(driver.undo_depth(), 0);
}
