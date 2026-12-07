use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_state::{
    AnnotationType, ConfigurationError, EditError, Transaction as ByteTransaction,
    utf16::{
        ChangePermission, ChangeSet, EditorSelection, EditorState, SelectionRange, StateConfig,
        StateContext, StateEffectType, StateField, StateFieldOptions, Text, TextInput,
        TransactionChanges, TransactionExtension, TransactionFilterResult, TransactionPlan,
        TransactionSpec,
    },
};
use serde_json::{Value, json};

type Base = (String, usize, usize);

fn see(state: &StateContext<'_>) -> Base {
    (
        state.text().to_json(),
        state.selection().main().head(),
        state.selection().ranges().len(),
    )
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Vec<Value>>>);

impl Trace {
    fn push(&self, event: Value) {
        self.0.lock().unwrap().push(event);
    }

    fn take(&self) -> Vec<Value> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

#[test]
fn field_identity_and_callback_order_match_pinned_state() {
    for line in include_str!("fixtures/utf16_state_fields.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let scenario = case["scenario"].as_str().unwrap();
        let trace = Trace::default();
        let effect = StateEffectType::<&str>::new();
        let extended = AnnotationType::<&str>::new();
        let missing = StateField::new(|_| Ok(0usize), |old, _| Ok(*old));
        let missing_id = missing.reader();
        let base = StateField::define(
            |_| panic!("the default initializer ran"),
            {
                let trace = trace.clone();
                let (effect, extended) = (effect.clone(), extended.clone());
                move |old, update| {
                    let tr = update.transaction();
                    let next = see(update.state());
                    trace.push(json!([
                        "update-base",
                        old,
                        next,
                        see(&update.start().context()),
                        !update.changes().is_empty(),
                        tr.selection.as_ref().map(|s| s.ranges().len()),
                        tr.effects
                            .iter()
                            .map(|e| e.get(&effect).unwrap())
                            .collect::<Vec<_>>(),
                        tr.annotation(&extended),
                        tr.annotation(ByteTransaction::time_annotation()),
                        tr.scroll_into_view,
                    ]));
                    Ok(next)
                }
            },
            StateFieldOptions::<Base>::default().compare({
                let trace = trace.clone();
                move |old, next| {
                    trace.push(json!(["compare-base", old, next]));
                    old == next
                }
            }),
        );
        let id = base.reader();
        let derived = StateField::new(
            {
                let trace = trace.clone();
                move |state| {
                    trace.push(json!(["create-derived"]));
                    Ok(state.text().len() + state.field(&id)?.unwrap().1)
                }
            },
            {
                let trace = trace.clone();
                move |old, update| {
                    trace.push(json!(["update-derived", old]));
                    let state = update.state();
                    Ok(state.text().len() + state.field(&id)?.unwrap().1)
                }
            },
        );
        let shared = StateField::define_shared(
            {
                let trace = trace.clone();
                move |state| {
                    trace.push(json!([
                        "create-shared",
                        see(state),
                        *state.field(&id)?.unwrap(),
                        state.field(&missing_id)?.as_deref(),
                    ]));
                    // The shared allocation represents the object, not its scalar payload.
                    Ok(Arc::new(0))
                }
            },
            {
                let trace = trace.clone();
                move |old, update| {
                    trace.push(json!([
                        "update-shared",
                        *update.state().field(&id)?.unwrap()
                    ]));
                    Ok(if update.changes().is_empty() {
                        old.clone()
                    } else {
                        Arc::new(**old)
                    })
                }
            },
            StateFieldOptions::default(),
        );
        let hook = |label| {
            let trace = trace.clone();
            move |start: &EditorState, plan: &TransactionPlan| {
                trace.push(json!([
                    label,
                    *start.field(&id).unwrap().unwrap(),
                    !plan.changes.is_empty()
                ]));
            }
        };
        let (change, filter, extend) = (
            hook("change-filter"),
            hook("transaction-filter"),
            hook("extend"),
        );
        let denied = scenario == "denied";
        let config = StateConfig::default()
            .with_field(&derived)
            .with_field(&shared)
            .with_field(&base)
            .with_field(base.init({
                let trace = trace.clone();
                move |s| {
                    let value = see(s);
                    trace.push(json!(["init-base", value]));
                    Ok(value)
                }
            }))
            .with_field(base.init(|_| panic!("the second initializer ran")))
            .with_field(&derived.clone())
            .with_change_filter(move |s, plan| {
                change(s, plan);
                if denied {
                    ChangePermission::Reject
                } else {
                    ChangePermission::Allow
                }
            })
            .with_transaction_filter(move |s, plan| {
                filter(s, &plan);
                Ok(TransactionFilterResult::Transaction(plan))
            })
            .with_transaction_extender({
                let effect = effect.clone();
                move |s, plan| {
                    extend(s, plan);
                    TransactionExtension {
                        effects: vec![effect.of("extended")],
                        annotations: vec![extended.of("extra")],
                        scroll_into_view: true,
                    }
                }
            });
        let text = Text::from_json(r#"["a😀","\ud800z"]"#).unwrap();
        let selection = EditorSelection::new(
            vec![SelectionRange::new(0, 0), SelectionRange::new(2, 2)],
            1,
        )
        .unwrap();
        let start = EditorState::new_with_config(TextInput::Text(&text), selection.clone(), config)
            .unwrap();
        assert_eq!(json!(trace.take()), case["initial"], "{scenario}");
        let snapshot = |state: &EditorState| {
            json!([
                see(&state.context()),
                *state.field(&base).unwrap().unwrap(),
                *state.field(&derived).unwrap().unwrap(),
                state.field(&missing).unwrap().as_deref(),
            ])
        };
        let run = |state: &EditorState, spec, expected: &Value| {
            let plan = state.resolve_transaction(&[spec]).unwrap();
            assert_eq!(json!(trace.take()), expected["hooks"], "{scenario}");
            let accepted = plan.apply(state).unwrap();
            assert_eq!(json!(trace.take()), expected["fields"], "{scenario}");
            let next = accepted.state;
            let base_same = Arc::ptr_eq(
                &next.field(&id).unwrap().unwrap(),
                &state.field(&id).unwrap().unwrap(),
            );
            let shared_same = Arc::ptr_eq(
                &next.field(&shared).unwrap().unwrap(),
                &state.field(&shared).unwrap().unwrap(),
            );
            assert_eq!(
                json!([snapshot(&next), base_same, shared_same]),
                expected["result"],
                "{scenario}"
            );
            assert!(trace.take().is_empty(), "reading a snapshot ran callbacks");
            next
        };
        let changes = ChangeSet::from_json(r#"[2,[1,"\udbff"],3]"#).unwrap();
        let effects = [effect.of("original")];
        let time = ByteTransaction::time_annotation();
        let first_time = [time.of(17)];
        let next = run(
            &start,
            TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                selection: Some(&selection),
                effects: &effects,
                annotations: &first_time,
                unfiltered: scenario == "unfiltered",
                ..TransactionSpec::default()
            },
            &case["first"],
        );
        let second_time = [time.of(21)];
        let _ = run(
            &next,
            TransactionSpec {
                annotations: &second_time,
                ..TransactionSpec::default()
            },
            &case["second"],
        );
        assert_eq!(snapshot(&start), case["start"], "{scenario}");
        assert_eq!(snapshot(&next), case["retained"], "{scenario}");
        assert_eq!(start, start.clone());
    }
}

#[test]
fn low_level_updates_validate_before_fields_and_do_not_run_hooks() {
    let calls = Arc::new(AtomicUsize::new(0));
    let field = StateField::new(|s| Ok(s.text().len()), {
        let calls = calls.clone();
        move |old, update| {
            calls.fetch_add(1, Ordering::Relaxed);
            assert!(update.transaction().annotations.is_empty());
            assert!(update.transaction().effects.is_empty());
            if update.changes().is_empty() {
                Ok(old + 1)
            } else {
                Err(ConfigurationError::InvalidFieldData)
            }
        }
    });
    let config = StateConfig::default()
        .with_field(&field)
        .with_transaction_extender(|_, _| panic!("ran an extender on a low-level update"));
    let start = EditorState::new_with_config(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(0, 0),
        config,
    )
    .unwrap();
    let empty = ChangeSet::of(1, []).unwrap();
    let original = start.field(&field).unwrap().unwrap();
    assert_eq!(
        start
            .update(&empty, Some(EditorSelection::single(2, 2)))
            .unwrap_err(),
        EditError::InvalidSelection
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let delete = ChangeSet::from_json("[[1]]").unwrap();
    assert_eq!(
        start.update(&delete, None).unwrap_err(),
        EditError::Configuration(ConfigurationError::InvalidFieldData)
    );
    let next = start.update(&empty, None).unwrap().state;
    assert_eq!(*next.field(&field).unwrap().unwrap(), 2);
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert_eq!(*original, 1);
    assert!(Arc::ptr_eq(
        &original,
        &start.field(&field).unwrap().unwrap()
    ));
    assert_eq!(start.text().to_json(), r#"["\ud800"]"#);
    assert_eq!(start.to_json(), next.to_json());
    let restored =
        EditorState::from_json_with_config(&next.to_json(), next.config().clone()).unwrap();
    assert_eq!(*restored.field(&field).unwrap().unwrap(), 1);
}

#[test]
fn field_dependency_cycles_fail_creation_or_application() {
    let id = Arc::new(OnceLock::new());
    let field = StateField::new(|_| Ok(5), {
        let id = id.clone();
        move |_, update| Ok(*update.state().field(id.get().unwrap())?.unwrap())
    });
    assert!(id.set(field.reader()).is_ok());
    let config = StateConfig::default().with_field(&field);
    let text = TextInput::Units(&[]);
    let selection = EditorSelection::single(0, 0);
    let state = EditorState::new_with_config(text, selection.clone(), config.clone()).unwrap();
    let plan = state.resolve_transaction(&[]).unwrap();
    assert_eq!(
        plan.apply(&state).unwrap_err(),
        EditError::Configuration(ConfigurationError::DependencyCycle)
    );
    assert_eq!(*state.field(&field).unwrap().unwrap(), 5);

    let config = config.with_field(field.init(move |s| Ok(*s.field(id.get().unwrap())?.unwrap())));
    assert_eq!(
        EditorState::new_with_config(text, selection, config).unwrap_err(),
        EditError::Configuration(ConfigurationError::DependencyCycle)
    );
}
