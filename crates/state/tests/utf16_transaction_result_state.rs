use std::{
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

use codemirror_state::{
    ConfigurationError, EditError,
    TransactionCoordinates::Original,
    utf16::{
        CandidateFilterResult, ChangePermission, ChangeSet, ChangeSpec, EditorSelection,
        EditorState, PreparedTransaction, StateConfig, StateEffectType, StateField,
        StateFieldOptions, TextInput, TransactionChanges, TransactionExtension,
        TransactionFilterResult, TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

#[derive(Default)]
struct Trace {
    creates: AtomicUsize,
    updates: AtomicUsize,
    resolved: AtomicUsize,
    hooks: Mutex<Vec<Value>>,
    reads: Mutex<Vec<(&'static str, EditorState)>>,
    notified: Mutex<Vec<EditorState>>,
}

impl Trace {
    fn counts(&self) -> [usize; 2] {
        [self.creates.load(Relaxed), self.updates.load(Relaxed)]
    }
}

fn start(config: StateConfig) -> EditorState {
    EditorState::new_with_config(
        TextInput::Units(&[0xd800, 0xdc00]),
        EditorSelection::single(1, 1),
        config,
    )
    .unwrap()
}

#[test]
fn prepared_result_matches_the_pinned_lazy_state_witness() {
    for line in include_str!("fixtures/utf16_transaction_result_state.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let no_read = expected["mode"] == "no-read";
        let replace = expected["mode"] == "replace";
        let extend = expected["mode"] == "effect-only";
        let explicit_empty = matches!(
            expected["mode"].as_str(),
            Some("empty-effects" | "empty-annotations" | "explicit-false")
        );
        let trace = Arc::new(Trace::default());
        let extra = StateEffectType::new();
        let field = StateField::define(
            {
                let trace = trace.clone();
                move |s| {
                    assert_eq!(s.text().to_units(), [0xd800, 0xdc00]);
                    trace.creates.fetch_add(1, Relaxed);
                    Ok(Value::Null)
                }
            },
            {
                let trace = trace.clone();
                let extra = extra.clone();
                move |_, tr| {
                    trace.updates.fetch_add(1, Relaxed);
                    let doc = tr.transaction().new_doc(tr.start()).unwrap();
                    assert_eq!(&doc, tr.state().text());
                    Ok(
                        json!({"units": doc.to_units(), "extra": tr.transaction().effects.iter().any(|effect| effect.get(&extra).is_some())}),
                    )
                }
            },
            StateFieldOptions::default()
                .after_resolve({
                    let trace = trace.clone();
                    move |value: &Value, previous, _, result| {
                        assert!(previous.is_none());
                        assert_eq!(value["units"], json!(result.text().to_units()));
                        trace.resolved.fetch_add(1, Relaxed);
                        Ok(())
                    }
                })
                .after_update({
                    let trace = trace.clone();
                    move |_, previous, _, result| {
                        assert!(previous.is_none());
                        trace.notified.lock().unwrap().push(result.clone());
                        Ok(())
                    }
                }),
        );
        let install = StateConfig::default().with_field(&field).append();
        let reader = field.reader();
        let see = {
            let trace = trace.clone();
            move |label, tr: &PreparedTransaction<'_>| {
                assert!(trace.notified.lock().unwrap().is_empty());
                let doc = tr.new_doc().unwrap();
                tr.new_selection().unwrap();
                if !no_read {
                    let state = tr.state().unwrap();
                    let value = state.field(&reader).unwrap().unwrap();
                    assert!(ptr::eq(doc, state.text()));
                    assert!(ptr::eq(state, tr.state().unwrap()));
                    assert!(Arc::ptr_eq(
                        &value,
                        &tr.state().unwrap().field(&reader).unwrap().unwrap()
                    ));
                    trace.reads.lock().unwrap().push((label, state.clone()));
                }
                let [creates, updates] = trace.counts();
                assert_eq!(trace.resolved.load(Relaxed), updates);
                trace
                    .hooks
                    .lock()
                    .unwrap()
                    .push(json!([label, creates, updates]));
            }
        };
        let config = StateConfig::default()
            .with_candidate_filter({
                let see = see.clone();
                move |tr| {
                    see("next filter", tr);
                    Ok(CandidateFilterResult::Keep)
                }
            })
            .with_candidate_filter({
                let see = see.clone();
                let install = install.clone();
                move |tr| {
                    see("first filter", tr);
                    Ok(if replace {
                        CandidateFilterResult::Specs(vec![(
                            Original,
                            TransactionPlan {
                                effects: vec![install.clone()],
                                ..TransactionPlan::new(ChangeSet::from_json("[[1],1]").unwrap())
                            },
                        )])
                    } else {
                        CandidateFilterResult::Keep
                    })
                }
            })
            .with_candidate_extender({
                let see = see.clone();
                move |tr| {
                    see("next extender", tr);
                    Ok(TransactionExtension::default())
                }
            })
            .with_optional_candidate_extender(move |tr| {
                see("first extender", tr);
                Ok((extend || explicit_empty).then(|| TransactionExtension {
                    effects: extend.then(|| extra.of(())).into_iter().collect(),
                    ..TransactionExtension::default()
                }))
            });
        let start = start(config);
        let changes = ChangeSet::from_json("[1,[1]]").unwrap();
        let prepared = start
            .prepare_transaction(&[TransactionSpec {
                changes: (!extend).then_some(TransactionChanges::Prepared(&changes)),
                effects: &[install],
                ..TransactionSpec::default()
            }])
            .unwrap();
        assert!(ptr::eq(prepared.start(), &start));
        assert_eq!(json!(trace.counts()), expected["before"]);
        assert_eq!(json!(*trace.hooks.lock().unwrap()), expected["trace"]);
        assert!(trace.notified.lock().unwrap().is_empty());
        let resolved = prepared.state().unwrap().clone();
        assert!(trace.notified.lock().unwrap().is_empty());
        let applied = prepared.apply().unwrap();
        assert!(applied.state.same_snapshot(&resolved));
        assert_eq!(json!(trace.counts()), expected["after"]);
        assert_eq!(trace.resolved.load(Relaxed), trace.updates.load(Relaxed));
        assert_eq!(json!(applied.doc_changed()), expected["docChanged"]);
        assert_eq!(
            &applied.inverse.apply(applied.state.text()).unwrap(),
            start.text()
        );
        let value = applied.state.field(&field).unwrap().unwrap();
        assert_eq!(*value, expected["result"]);
        assert!(start.field(&field).unwrap().is_none());
        let notified = trace.notified.lock().unwrap();
        assert_eq!(notified.len(), 1);
        assert!(notified[0].same_snapshot(&applied.state));
        let reads = trace.reads.lock().unwrap();
        if no_read {
            assert!(reads.is_empty());
        } else {
            let first = &reads
                .iter()
                .find(|(label, _)| *label == "first filter")
                .unwrap()
                .1;
            let next = &reads
                .iter()
                .find(|(label, _)| *label == "next filter")
                .unwrap()
                .1;
            assert_eq!(*first.field(&field).unwrap().unwrap(), expected["probed"]);
            for (label, observed) in reads.iter() {
                if *label != "first filter" {
                    assert!(next.same_snapshot(observed));
                }
            }
            assert_eq!(
                json!(first.same_snapshot(next)),
                expected["sameFirstAsNext"]
            );
            assert_eq!(
                json!(next.same_snapshot(&applied.state)),
                expected["sameNextAsFinal"]
            );
            assert_eq!(
                Arc::ptr_eq(&next.field(&field).unwrap().unwrap(), &value),
                !extend && !explicit_empty
            );
        }
    }
}

#[test]
fn update_specs_consumes_the_cached_candidate() {
    let reads = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let field = StateField::new(|_| Ok(0), {
        let calls = calls.clone();
        move |old, _| {
            calls.fetch_add(1, Relaxed);
            Ok(old + 1)
        }
    });
    let config = StateConfig::default()
        .with_field(&field)
        .with_candidate_filter({
            let reads = reads.clone();
            move |tr| {
                reads.lock().unwrap().push(tr.state()?.clone());
                Ok(CandidateFilterResult::Keep)
            }
        });
    let start = start(config);
    let tr = start
        .update_specs(
            &[ChangeSpec {
                range: 1..2,
                insert: TextInput::Units(&[]),
            }],
            None,
        )
        .unwrap();
    assert_eq!(tr.state.text().to_units(), [0xd800]);
    assert_eq!(calls.load(Relaxed), 1);
    assert!(tr.state.same_snapshot(&reads.lock().unwrap()[0]));
}

#[test]
fn failed_state_reads_are_cached_and_only_committed_results_notify() {
    let calls = Arc::new(AtomicUsize::new(0));
    let notices = Arc::new(AtomicUsize::new(0));
    let field = StateField::define(
        |_| Ok(()),
        {
            let calls = calls.clone();
            move |_, update| {
                calls.fetch_add(1, Relaxed);
                if update.changes().is_empty() {
                    Ok(())
                } else {
                    Err(ConfigurationError::InvalidFieldData)
                }
            }
        },
        StateFieldOptions::default().after_update({
            let notices = notices.clone();
            move |_, _, _, _| {
                notices.fetch_add(1, Relaxed);
                Ok(())
            }
        }),
    );
    let error = EditError::Configuration(ConfigurationError::InvalidFieldData);
    let change = ChangeSet::from_json("[1,[1]]").unwrap();
    let spec = TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&change)),
        ..TransactionSpec::default()
    };
    let start = start(
        StateConfig::default()
            .with_field(&field)
            .with_candidate_filter(move |tr| {
                assert_eq!(tr.state().unwrap_err(), error);
                Ok(CandidateFilterResult::Replace(TransactionPlan::new(
                    ChangeSet::of(2, [])?,
                )))
            }),
    );
    let failed = start
        .prepare_transaction(&[TransactionSpec {
            unfiltered: true,
            ..spec
        }])
        .unwrap();
    assert_eq!(failed.state().unwrap_err(), error);
    assert_eq!(failed.state().unwrap_err(), error);
    assert_eq!(failed.apply().unwrap_err(), error);
    assert_eq!(calls.load(Relaxed), 1);
    assert_eq!(notices.load(Relaxed), 0);
    let recovered = start.prepare_transaction(&[spec]).unwrap();
    assert!(!recovered.plan().doc_changed());
    recovered.state().unwrap();
    assert_eq!(calls.load(Relaxed), 3);
    assert_eq!(notices.load(Relaxed), 0);
    drop(recovered);
    assert_eq!(notices.load(Relaxed), 0);
    let accepted = start.prepare_transaction(&[spec]).unwrap().apply().unwrap();
    assert!(!accepted.doc_changed());
    assert_eq!(calls.load(Relaxed), 5);
    assert_eq!(notices.load(Relaxed), 1);
}

#[test]
fn mixed_hooks_keep_order_and_mutable_drafts_drop_cached_state() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::new(Mutex::new(Vec::new()));
    let record = |label| {
        let trace = trace.clone();
        move || trace.lock().unwrap().push(label)
    };
    let config = StateConfig::default()
        .with_change_filter({
            let record = record("change");
            move |_, _| {
                record();
                ChangePermission::Allow
            }
        })
        .with_transaction_filter({
            let record = record("legacy filter");
            move |_, plan| {
                record();
                Ok(TransactionFilterResult::Transaction(plan))
            }
        })
        .with_candidate_filter({
            let record = record("candidate filter");
            let observed = observed.clone();
            move |tr| {
                record();
                observed.lock().unwrap().push(tr.state()?.clone());
                Ok(CandidateFilterResult::Keep)
            }
        })
        .with_candidate_extender({
            let record = record("candidate extender");
            let observed = observed.clone();
            move |tr| {
                record();
                observed.lock().unwrap().push(tr.state()?.clone());
                Ok(TransactionExtension::default())
            }
        })
        .with_transaction_extender({
            let record = record("legacy extender");
            move |_, _| {
                record();
                TransactionExtension::default()
            }
        });
    let start = start(config);
    let mut draft = start.resolve_transaction(&[]).unwrap();
    draft.changes = ChangeSet::from_json("[1,[1]]").unwrap();
    let accepted = draft.apply(&start).unwrap();
    assert_eq!(accepted.state.text().to_units(), [0xd800]);
    assert_eq!(
        *trace.lock().unwrap(),
        [
            "change",
            "candidate filter",
            "legacy filter",
            "legacy extender",
            "candidate extender"
        ]
    );
    let observed = observed.lock().unwrap();
    assert!(!observed[0].same_snapshot(&observed[1]));
    assert!(!observed[1].same_snapshot(&accepted.state));
}
