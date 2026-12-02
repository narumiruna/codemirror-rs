use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_state::{
    ConfigurationError, EditError, Transaction as ByteTransaction,
    utf16::{
        ChangePermission, ChangeSet, ChangeSpec, EditorSelection, EditorState, SelectionRange,
        StateConfig, StateContext, StateField, StateFieldOptions, Text, TextInput,
        TransactionChanges, TransactionExtension, TransactionFilterResult, TransactionPlan,
        TransactionSpec,
    },
};
use serde_json::{Value, json, value::RawValue};

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Vec<Value>>>);

impl Trace {
    fn record(&self, event: Value) {
        self.0.lock().unwrap().push(event);
    }

    fn take(&self) -> Value {
        json!(std::mem::take(&mut *self.0.lock().unwrap()))
    }
}

fn view(s: &StateContext<'_>) -> Value {
    json!([
        s.text().to_json(),
        s.selection()
            .ranges()
            .iter()
            .map(SelectionRange::head)
            .collect::<Vec<_>>(),
        s.selection().main_index(),
    ])
}

fn cursors(b: usize) -> EditorSelection {
    EditorSelection::new(
        vec![SelectionRange::new(0, 0), SelectionRange::new(b, b)],
        1,
    )
    .unwrap()
}

#[test]
fn root_reconfiguration_matches_state_6_7_6() {
    let mut rows = include_str!("fixtures/utf16_state_reconfigure.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let initial = rows.next().unwrap();
    assert_eq!(initial["version"], "6.7.6");
    let trace = Trace::default();
    let keep = StateField::define(
        |_| panic!("the initializer should be used"),
        {
            let trace = trace.clone();
            move |old: &String, update| {
                trace.record(json!(["update-keep", view(update.state())]));
                Ok(old.clone())
            }
        },
        StateFieldOptions::default().compare(|old, next| old == next),
    );
    let keep_init = keep.init({
        let trace = trace.clone();
        move |s| {
            trace.record(json!(["init-keep", view(s)]));
            Ok("kept".to_owned())
        }
    });
    let gone = StateField::new(|_| Ok(77), |_, _| panic!("removed field updated"));
    let gone_id = gone.reader();
    let seed = {
        let trace = trace.clone();
        StateField::new(
            |_| panic!("effective initializer not used"),
            move |old, _| {
                trace.record(json!(["update-seed", old]));
                Ok(old + 1)
            },
        )
    };
    let seed_id = seed.reader();
    let seed_target = seed.init({
        let trace = trace.clone();
        let keep = keep.reader();
        move |s| {
            trace.record(json!(["init-seed", view(s), s.field(&keep)?.as_deref()]));
            Ok(100 + s.text().len() + s.selection().main().head())
        }
    });
    let added = StateField::new(
        {
            let trace = trace.clone();
            move |s| {
                trace.record(json!(["create-added"]));
                let value = *s.field(&seed_id)?.unwrap();
                trace.record(json!([
                    "preview",
                    view(s),
                    value,
                    s.field(&gone_id)?.as_deref()
                ]));
                Ok(value)
            }
        },
        {
            let trace = trace.clone();
            move |old, update| {
                let s = update.state();
                let value = *s.field(&seed_id)?.unwrap();
                let proposed = update.transaction().new_selection(update.start()).unwrap();
                trace.record(json!([
                    "update-added",
                    old,
                    view(s),
                    proposed.ranges().len(),
                    value,
                    update.start().field(&seed_id)?.as_deref(),
                    update.start().field(&gone_id)?.as_deref(),
                    s.field(&gone_id)?.as_deref(),
                    !update.changes().is_empty(),
                ]));
                Ok(old + value)
            }
        },
    );
    let old_config = StateConfig::new(&[u16::from(b':'); 2], true)
        .with_field(keep_init.clone())
        .with_field(seed.init(|_| Ok(10)))
        .with_field(&gone)
        .with_transaction_filter({
            let trace = trace.clone();
            move |_, plan| {
                trace.record(json!(["old-filter", !plan.changes.is_empty()]));
                Ok(TransactionFilterResult::Transaction(plan))
            }
        });
    let text = Text::from_json(r#"["a😀","\ud800z"]"#).unwrap();
    let start =
        EditorState::new_with_config(TextInput::Text(&text), cursors(2), old_config).unwrap();
    let final_config = StateConfig::new(&[], true)
        .with_field(&added)
        .with_field(&seed)
        .with_field(keep_init.clone())
        .reconfigure();
    let event = ByteTransaction::user_event_annotation();
    let target = StateConfig::new(&[u16::from(b'|')], false)
        .with_field(&added)
        .with_field(seed_target)
        .with_field(keep_init)
        .with_change_filter({
            let trace = trace.clone();
            move |_, plan| {
                trace.record(json!(["new-change-filter", !plan.changes.is_empty()]));
                if plan
                    .annotation(event)
                    .is_some_and(|action| action == "extend")
                {
                    ChangePermission::Reject
                } else {
                    ChangePermission::Allow
                }
            }
        })
        .with_transaction_filter({
            let trace = trace.clone();
            move |_, plan| {
                trace.record(json!(["new-filter", !plan.changes.is_empty()]));
                if plan
                    .annotation(event)
                    .is_some_and(|action| action == "drop")
                {
                    Ok(TransactionFilterResult::Specs(vec![]))
                } else {
                    Ok(TransactionFilterResult::Transaction(plan))
                }
            }
        })
        .with_transaction_extender({
            let trace = trace.clone();
            let final_config = final_config.clone();
            move |_, plan| {
                let action = plan.annotation(event);
                trace.record(json!(["new-extender", action, !plan.changes.is_empty()]));
                TransactionExtension {
                    effects: action
                        .filter(|action| *action == "extend")
                        .map(|_| final_config.clone())
                        .into_iter()
                        .collect(),
                    ..TransactionExtension::default()
                }
            }
        })
        .reconfigure();
    let poison = StateField::<()>::new(|_| panic!("discarded config was evaluated"), |_, _| Ok(()));
    let discarded = StateConfig::default().with_field(&poison).reconfigure();
    let snapshot = |s: &EditorState| {
        json!([
            view(&s.context()),
            String::from_utf16(s.line_break()).unwrap(),
            s.config().allow_multiple_selections(),
            s.field(&seed).unwrap().as_deref(),
            s.field(&added).unwrap().as_deref(),
            s.field(&gone).unwrap().as_deref(),
        ])
    };
    assert_eq!(trace.take(), initial["initial"]);
    assert_eq!(snapshot(&start), initial["state"]);
    let selection = cursors(4);
    let mut state = start.clone();
    let replaced_units = [0xdbff, u16::from(b':'), u16::from(b':'), u16::from(b'x')];
    let replacements = [ChangeSpec {
        range: 2..3,
        insert: TextInput::Units(&replaced_units),
    }];
    let inserted_units = [u16::from(b'|'), u16::from(b'y')];
    let insertions = [ChangeSpec {
        range: 0..0,
        insert: TextInput::Units(&inserted_units),
    }];
    let discard = TransactionSpec {
        effects: std::slice::from_ref(&discarded),
        ..TransactionSpec::default()
    };
    let selected = TransactionSpec {
        selection: Some(&selection),
        ..TransactionSpec::default()
    };
    for (name, specs) in [
        (
            "replace",
            vec![
                discard,
                TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&replacements)),
                    effects: std::slice::from_ref(&target),
                    ..selected
                },
            ],
        ),
        (
            "drop",
            vec![TransactionSpec {
                user_event: Some("drop"),
                ..discard
            }],
        ),
        (
            "extend",
            vec![TransactionSpec {
                changes: Some(TransactionChanges::Specs(&insertions)),
                user_event: Some("extend"),
                ..TransactionSpec {
                    selection: Some(&selection),
                    ..discard
                }
            }],
        ),
        ("follow-up", vec![selected]),
    ] {
        let row = rows.next().unwrap();
        assert_eq!(row["name"], name);
        let plan = state.resolve_transaction(&specs).unwrap();
        assert_eq!(trace.take(), row["hooks"], "{name}: resolve");
        let applied = plan.apply(&state).unwrap();
        assert_eq!(trace.take(), row["fields"], "{name}: apply");
        let next = applied.state;
        let kept = Arc::ptr_eq(
            &next.field(&keep).unwrap().unwrap(),
            &state.field(&keep).unwrap().unwrap(),
        );
        let names: Vec<_> = applied
            .effects
            .iter()
            .map(|effect| {
                [
                    ("discarded", &discarded),
                    ("target", &target),
                    ("final", &final_config),
                ]
                .into_iter()
                .find_map(|(name, want)| effect.same_value(want).then_some(name))
                .unwrap()
            })
            .collect();
        assert_eq!(json!(names), row["effects"], "{name}: effects");
        assert_eq!(json!(kept), row["kept"], "{name}: identity");
        assert_eq!(snapshot(&next), row["state"], "{name}: state");
        assert_eq!(&applied.inverse.apply(next.text()).unwrap(), state.text());
        state = next;
    }
    assert!(rows.next().is_none());
    assert_eq!(snapshot(&start), initial["state"]);
    assert_eq!(trace.take(), json!([]));
}

#[test]
fn failed_reconfiguration_does_not_change_the_start_snapshot() {
    let stable = StateField::new(|_| Ok(1), |old, _| Ok(old + 1));
    let start = EditorState::new_with_config(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(0, 0),
        StateConfig::default().with_field(&stable),
    )
    .unwrap();
    let value = start.field(&stable).unwrap().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let rejected = StateField::new(
        {
            let calls = calls.clone();
            move |_| {
                calls.fetch_add(1, Ordering::Relaxed);
                Err(ConfigurationError::InvalidFieldData)
            }
        },
        |_: &(), _| panic!("the initializer failed"),
    );
    let mut plan = TransactionPlan::new(ChangeSet::from_json(r#"[[1,"\udfff"]]"#).unwrap());
    plan.effects
        .push(StateConfig::default().with_field(&rejected).reconfigure());
    let invalid = TransactionPlan {
        selection: Some(EditorSelection::single(2, 2)),
        ..plan.clone()
    };
    assert_eq!(
        invalid.apply(&start).unwrap_err(),
        EditError::InvalidSelection
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(
        plan.apply(&start).unwrap_err(),
        EditError::Configuration(ConfigurationError::InvalidFieldData)
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(start.field(&rejected).unwrap().is_none());
    assert!(Arc::ptr_eq(&value, &start.field(&stable).unwrap().unwrap()));
    assert_eq!(start.text().to_json(), r#"["\ud800"]"#);
    let next = start
        .update(&ChangeSet::of(1, []).unwrap(), None)
        .unwrap()
        .state;
    assert_eq!(*next.field(&stable).unwrap().unwrap(), 2);
}

#[test]
fn replacement_preserves_restored_values_until_the_field_is_removed() {
    let field = StateField::define_shared(
        |_| Ok(Arc::new(Text::from_json(r#"["\ud800"]"#).unwrap())),
        |old, _| Ok(old.clone()),
        StateFieldOptions::default(),
    );
    let codec = [field.json(
        "payload",
        |value, _| Ok(RawValue::from_string(value.to_json()).unwrap()),
        |raw, _| Text::from_json(raw.get()).map_err(|_| ConfigurationError::InvalidFieldData),
    )];
    let json = r#"{"doc":"","selection":{"ranges":[{"anchor":0,"head":0}],"main":0},"payload":["\udfff"]}"#;
    let config = StateConfig::default().with_field(&field);
    let restored = EditorState::from_json_with_fields(json, config.clone(), &codec).unwrap();
    let install = |state: &EditorState, config: StateConfig| {
        state
            .resolve_transaction(&[TransactionSpec {
                effects: &[config.reconfigure()],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply(state)
            .unwrap()
            .state
    };
    let retained = install(&restored, config.clone());
    let old = restored.field(&field).unwrap().unwrap();
    assert!(Arc::ptr_eq(&old, &retained.field(&field).unwrap().unwrap()));
    assert_eq!(retained.to_json_with_fields(&codec).unwrap(), json);
    let empty = install(&retained, StateConfig::default());
    assert!(empty.field(&field).unwrap().is_none());
    assert_eq!(empty.to_json_with_fields(&codec).unwrap(), empty.to_json());
    let readded = install(&empty, config);
    assert_eq!(
        readded.field(&field).unwrap().unwrap().to_json(),
        r#"["\ud800"]"#
    );
    assert_eq!(restored.to_json_with_fields(&codec).unwrap(), json);
}
