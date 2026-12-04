//! Replay the lazy change-filter candidate from @codemirror/state 6.7.6.

use std::{
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

use codemirror_state::{
    Assoc, EditError, MapMode,
    utf16::{
        CandidateFilterResult, ChangePermission, ChangeSet, EditorSelection, EditorState,
        PreparedTransaction, StateConfig, StateEffect, StateEffectType, StateField,
        StateFieldOptions, Text, TextInput, TransactionChanges, TransactionExtension,
        TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

const SOURCE: &str = r#"["A😀B","C\udc00"]"#;
const EVENT: &str = "input.change-filter";

#[derive(Default)]
struct Trace {
    creates: AtomicUsize,
    updates: AtomicUsize,
    notifications: Mutex<Vec<usize>>,
    hooks: Mutex<Vec<Value>>,
    mappings: Mutex<Vec<Value>>,
    snapshots: Mutex<Vec<EditorState>>,
}

impl Trace {
    fn counts(&self) -> [usize; 2] {
        [self.creates.load(Relaxed), self.updates.load(Relaxed)]
    }

    fn snapshot_id(&self, state: &EditorState) -> usize {
        let mut snapshots = self.snapshots.lock().unwrap();
        snapshots
            .iter()
            .position(|snapshot| snapshot.same_snapshot(state))
            .unwrap_or_else(|| {
                snapshots.push(state.clone());
                snapshots.len() - 1
            })
    }
}

#[derive(Clone)]
struct Observer {
    trace: Arc<Trace>,
    read: bool,
    position: StateEffectType<usize>,
}

impl Observer {
    fn new(read: bool) -> Self {
        let trace = Arc::new(Trace::default());
        let position = StateEffectType::with_mapping({
            let trace = trace.clone();
            move |pos, desc| {
                trace
                    .mappings
                    .lock()
                    .unwrap()
                    .push(json!([pos, desc.length(), desc.new_length()]));
                desc.map_pos(*pos, Assoc::Before, MapMode::Simple)
            }
        });
        Self {
            trace,
            read,
            position,
        }
    }

    fn position(&self, effects: &[StateEffect]) -> usize {
        *effects
            .iter()
            .find_map(|effect| effect.get(&self.position))
            .unwrap()
    }

    fn record(
        &self,
        label: &str,
        plan: &TransactionPlan,
        doc: &Text,
        selection: &EditorSelection,
        snapshot: Option<usize>,
    ) {
        assert!(self.trace.notifications.lock().unwrap().is_empty());
        let [creates, updates] = self.trace.counts();
        self.trace
            .hooks
            .lock()
            .unwrap()
            .push(json!([label, creates, updates, snapshot, {
                "changes": plan.changes.to_json(),
                "doc": doc.to_json(),
                "selection": [selection.main().anchor(), selection.main().head()],
                "position": self.position(&plan.effects),
                "userEvent": plan.is_user_event(EVENT),
                "scroll": plan.scroll_into_view,
            }]));
    }

    fn candidate(&self, label: &str, candidate: &PreparedTransaction<'_>) -> Result<(), EditError> {
        assert_eq!(candidate.start().text().to_json(), SOURCE);
        let doc = candidate.new_doc()?;
        let selection = candidate.new_selection()?;
        let snapshot = if self.read {
            let state = candidate.state()?;
            assert!(ptr::eq(state, candidate.state()?));
            assert!(ptr::eq(doc, state.text()));
            Some(self.trace.snapshot_id(state))
        } else {
            None
        };
        self.record(label, candidate.plan(), doc, &selection, snapshot);
        Ok(())
    }

    fn change_filter(
        &self,
        label: &'static str,
        permission: ChangePermission,
    ) -> impl Fn(&PreparedTransaction<'_>) -> Result<ChangePermission, EditError> + use<> {
        let observe = self.clone();
        move |candidate| {
            observe.candidate(label, candidate)?;
            Ok(permission.clone())
        }
    }

    fn config(&self, mode: &str) -> StateConfig {
        StateConfig::default()
            .with_candidate_change_filter(self.change_filter(
                "change-first",
                match mode {
                    "protect-empty" => ChangePermission::Protect(Vec::new()),
                    "protect-joined" => ChangePermission::Protect(std::iter::once(2..3).collect()),
                    _ => ChangePermission::Allow,
                },
            ))
            .with_change_filter({
                let observe = self.clone();
                let joined = mode == "protect-joined";
                move |start, plan| {
                    observe.record(
                        "change-draft",
                        plan,
                        &plan.new_doc(start).unwrap(),
                        &plan.new_selection(start).unwrap(),
                        None,
                    );
                    if joined {
                        ChangePermission::Protect(std::iter::once(1..2).collect())
                    } else {
                        ChangePermission::Allow
                    }
                }
            })
            .with_candidate_change_filter(self.change_filter(
                "change-decide",
                if mode == "reject" {
                    ChangePermission::Reject
                } else {
                    ChangePermission::Allow
                },
            ))
            .with_candidate_change_filter(
                self.change_filter("change-tail", ChangePermission::Allow),
            )
            .with_candidate_filter({
                let observe = self.clone();
                move |tr| {
                    observe.candidate("transaction", tr)?;
                    Ok(CandidateFilterResult::Keep)
                }
            })
            .with_candidate_extender({
                let observe = self.clone();
                move |tr| {
                    observe.candidate("extend", tr)?;
                    Ok(TransactionExtension::default())
                }
            })
    }
}

#[test]
fn candidate_change_filters_match_the_pinned_lazy_state_witness() {
    let doc = Text::from_json(SOURCE).unwrap();
    let changes = ChangeSet::from_json(r#"[2,[0,"Q"],[1,"\ud800X"],1,[1],2]"#).unwrap();
    for line in include_str!("fixtures/utf16_candidate_change_filter.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let mode = expected["mode"].as_str().unwrap();
        let read = expected["read"].as_bool().unwrap();
        let context = format!("{mode}, read={read}");
        let observe = Observer::new(read);
        let trace = &observe.trace;
        let field = StateField::define(
            {
                let trace = trace.clone();
                move |state| {
                    assert_eq!(state.text().to_json(), SOURCE);
                    Ok(trace.creates.fetch_add(1, Relaxed) + 1)
                }
            },
            {
                let trace = trace.clone();
                move |_, tr| {
                    assert_eq!(
                        tr.transaction().new_doc(tr.start()).unwrap(),
                        *tr.state().text()
                    );
                    Ok(trace.updates.fetch_add(1, Relaxed) + 1)
                }
            },
            StateFieldOptions::default().after_update({
                let trace = trace.clone();
                move |value, previous, _, result| {
                    assert!(previous.is_none());
                    let id = trace.snapshot_id(result);
                    let mut notifications = trace.notifications.lock().unwrap();
                    notifications.push(id);
                    assert_eq!(*value, trace.updates.load(Relaxed));
                    Ok(())
                }
            }),
        );
        let start = EditorState::new_with_config(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            observe.config(mode),
        )
        .unwrap();
        let install = StateConfig::default().with_field(&field).append();
        let prepared = start
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                selection: Some(&EditorSelection::single(7, 5)),
                effects: &[install, observe.position.of(5)],
                user_event: Some(EVENT),
                scroll_into_view: true,
                unfiltered: mode == "bypass",
                ..TransactionSpec::default()
            }])
            .unwrap();
        assert!(ptr::eq(prepared.start(), &start));
        assert_eq!(json!(trace.counts()), expected["before"], "{context}");
        assert_eq!(
            json!(*trace.hooks.lock().unwrap()),
            expected["trace"],
            "{context}"
        );
        assert_eq!(
            json!(*trace.mappings.lock().unwrap()),
            expected["mappings"],
            "{context}"
        );
        assert!(trace.notifications.lock().unwrap().is_empty());
        let wire = prepared.plan().changes.to_json();
        let applied = prepared.apply().unwrap();
        let snapshot = trace.snapshot_id(&applied.state);
        let selection = applied.state.selection().main();
        assert_eq!(
            json!({
                "changes": wire,
                "doc": applied.state.text().to_json(),
                "selection": [selection.anchor(), selection.head()],
                "position": observe.position(&applied.effects),
                "userEvent": applied.is_user_event(EVENT),
                "scroll": applied.scroll_into_view,
                "docChanged": applied.doc_changed(),
                "field": *applied.state.field(&field).unwrap().unwrap(),
                "snapshot": snapshot,
            }),
            expected["result"],
            "{context}"
        );
        assert_eq!(json!(trace.counts()), expected["after"], "{context}");
        assert_eq!(*trace.notifications.lock().unwrap(), [snapshot]);
        assert_eq!(applied.inverse.apply(applied.state.text()).unwrap(), doc);
        assert!(start.field(&field).unwrap().is_none());
        // Retained snapshots also share the configuration that owns these hooks.
        trace.snapshots.lock().unwrap().clear();
    }
}

#[test]
fn candidate_change_filter_errors_and_invalid_ranges_do_not_publish() {
    for expected in [EditError::MismatchedLength, EditError::InvalidRange] {
        let evaluated = Arc::new(AtomicUsize::new(0));
        let field = StateField::define(
            |_| Ok(()),
            {
                let evaluated = evaluated.clone();
                move |_, _| {
                    evaluated.fetch_add(1, Relaxed);
                    Ok(())
                }
            },
            StateFieldOptions::default()
                .after_update(|_, _, _, _| panic!("discarded preview notified")),
        );
        let config = StateConfig::default()
            .with_field(&field)
            .with_candidate_change_filter(move |candidate| {
                candidate.state()?;
                if expected == EditError::InvalidRange {
                    Ok(ChangePermission::Protect(std::iter::once(0..2).collect()))
                } else {
                    Err(expected)
                }
            })
            .with_change_filter(move |_, _| {
                assert_eq!(
                    expected,
                    EditError::InvalidRange,
                    "callback error must short-circuit"
                );
                ChangePermission::Allow
            })
            .with_candidate_filter(|_| panic!("failure reached transaction filters"))
            .with_candidate_extender(|_| panic!("failure reached transaction extenders"));
        let start = EditorState::new_with_config(
            TextInput::Units(&[0xd800]),
            EditorSelection::single(0, 0),
            config,
        )
        .unwrap();
        assert_eq!(start.prepare_transaction(&[]).unwrap_err(), expected);
        assert_eq!(evaluated.load(Relaxed), 1);
    }
}
