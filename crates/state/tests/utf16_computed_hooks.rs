use std::sync::{Arc, Mutex};

use codemirror_state::{
    AnnotationType, ConfigurationError,
    utf16::{
        CHANGE_FILTER, CandidateFilterResult, ChangeFilter, ChangePermission, ChangeSpec,
        Compartment, EditorSelection, EditorState, Extension, Precedence, StateConfig,
        StateEffectType, StateField, StateFieldOptions, TRANSACTION_EXTENDER, TRANSACTION_FILTER,
        Text, TextInput, TransactionChanges, TransactionExtender, TransactionExtension,
        TransactionFilter, TransactionFilterResult, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn log_filter(hooks: &Mutex<Vec<String>>, name: &str, doc: &Text) {
    let first_line = doc.line(1).unwrap().text;
    let unit = first_line
        .iter_units(0..first_line.len())
        .unwrap()
        .nth(1)
        .map_or_else(|| "NaN".into(), |unit| unit.to_string());
    hooks.lock().unwrap().push(format!("{name}:{unit}"));
}

#[test]
fn computed_hooks_run_in_precedence_order_from_the_starting_state() {
    let hooks = Arc::new(Mutex::new(Vec::new()));
    let computed = Arc::new(Mutex::new(Vec::new()));
    let enable = StateEffectType::new();
    let enabled = StateField::define(
        |_| Ok(false),
        {
            let enable = enable.clone();
            move |value, update| {
                Ok(*value
                    || update
                        .transaction()
                        .effects
                        .iter()
                        .any(|e| e.get(&enable).is_some()))
            }
        },
        StateFieldOptions::default().compare(PartialEq::eq),
    );
    let slot = Compartment::new();
    let mark = AnnotationType::new();
    let extension = |name: &'static str| {
        let hooks = hooks.clone();
        let mark = mark.clone();
        move || {
            hooks.lock().unwrap().push(name.into());
            TransactionExtension {
                annotations: vec![mark.of(name)],
                ..TransactionExtension::default()
            }
        }
    };
    let fixed = extension("fixed extend");
    let settings = StateConfig::default()
        .with_change_filter({
            let hooks = hooks.clone();
            move |_, _| {
                hooks.lock().unwrap().push("fixed change".into());
                ChangePermission::Allow
            }
        })
        .with_transaction_filter({
            let hooks = hooks.clone();
            move |start, plan| {
                log_filter(&hooks, "fixed filter", &plan.new_doc(start)?);
                Ok(TransactionFilterResult::Transaction(plan))
            }
        })
        .with_transaction_extender(move |_, _| fixed());
    let slot_content = Extension::group([
        CHANGE_FILTER.from_field(enabled.reader(), {
            let computed = computed.clone();
            let protect = ChangeFilter::new({
                let hooks = hooks.clone();
                move |_| {
                    hooks.lock().unwrap().push("protect".into());
                    Ok(ChangePermission::Protect(std::iter::once(1..2).collect()))
                }
            });
            let allow = ChangeFilter::new(|_| Ok(ChangePermission::Allow));
            move |active| {
                computed.lock().unwrap().push("change");
                if *active {
                    protect.clone()
                } else {
                    allow.clone()
                }
            }
        }),
        TRANSACTION_FILTER.compute_many(|deps| deps.field(&enabled), {
            let computed = computed.clone();
            let filters = ["first", "second"].map(|name| {
                let hooks = hooks.clone();
                TransactionFilter::new(move |tr| {
                    log_filter(&hooks, name, tr.new_doc()?);
                    Ok(CandidateFilterResult::Keep)
                })
            });
            let enabled = enabled.reader();
            move |state| {
                computed.lock().unwrap().push("filter");
                let active = state
                    .field(&enabled)?
                    .ok_or(ConfigurationError::MissingField)?;
                Ok(if *active {
                    filters.to_vec()
                } else {
                    Vec::new()
                })
            }
        }),
        TRANSACTION_EXTENDER.compute(|deps| deps.document(), {
            let computed = computed.clone();
            let pair = extension("pair");
            let lone = extension("lone");
            let pair = TransactionExtender::new(move |_| Ok(Some(pair())));
            let lone = TransactionExtender::new(move |_| Ok(Some(lone())));
            move |state| {
                computed.lock().unwrap().push("extend");
                Ok(if state.text().line(1).unwrap().text.len() == 3 {
                    pair.clone()
                } else {
                    lone.clone()
                })
            }
        }),
    ])
    .with_precedence(Precedence::High);
    let doc = Text::from_json(r#"["a😀","\ud800\nz"]"#).unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([(&enabled).into(), settings.into(), slot.of(slot_content)]),
    )
    .unwrap();
    computed.lock().unwrap().clear();

    let enable = [enable.of(())];
    let remove = [slot.reconfigure(Extension::default())];
    let protected = [
        ChangeSpec {
            range: 1..2,
            insert: TextInput::Units(&[b'Q' as u16]),
        },
        ChangeSpec {
            range: 7..7,
            insert: TextInput::Units(&[0xdfff]),
        },
    ];
    let delete = [ChangeSpec {
        range: 1..2,
        insert: TextInput::Units(&[]),
    }];
    let cases = [
        TransactionSpec {
            effects: &enable,
            ..Default::default()
        },
        TransactionSpec {
            changes: Some(TransactionChanges::Specs(&protected)),
            ..Default::default()
        },
        TransactionSpec {
            changes: Some(TransactionChanges::Specs(&delete)),
            unfiltered: true,
            ..Default::default()
        },
        TransactionSpec {
            effects: &remove,
            ..Default::default()
        },
        TransactionSpec {
            changes: Some(TransactionChanges::Specs(&delete)),
            ..Default::default()
        },
    ];
    let rows = include_str!("fixtures/utf16_computed_hooks.jsonl").lines();
    assert_eq!(rows.clone().count(), cases.len());
    for (spec, row) in cases.into_iter().zip(rows) {
        let expected: Value = serde_json::from_str(row).unwrap();
        let transaction = state.prepare_transaction(&[spec]).unwrap().apply().unwrap();
        let next = &transaction.state;
        let changed = [
            !Arc::ptr_eq(
                &state.facet(&CHANGE_FILTER).unwrap(),
                &next.facet(&CHANGE_FILTER).unwrap(),
            ),
            !Arc::ptr_eq(
                &state.facet(&TRANSACTION_FILTER).unwrap(),
                &next.facet(&TRANSACTION_FILTER).unwrap(),
            ),
            !Arc::ptr_eq(
                &state.facet(&TRANSACTION_EXTENDER).unwrap(),
                &next.facet(&TRANSACTION_EXTENDER).unwrap(),
            ),
        ];
        let mut recomputed = std::mem::take(&mut *computed.lock().unwrap());
        recomputed.sort_unstable();
        let marks: Vec<_> = transaction
            .annotations
            .iter()
            .filter_map(|entry| entry.get(&mark).copied())
            .collect();
        assert_eq!(
            json!({
                "name": expected["name"], "hooks": std::mem::take(&mut *hooks.lock().unwrap()),
                "computed": recomputed, "changed": changed, "marks": marks, "doc": next.text().to_json(),
            }),
            expected
        );
        state = transaction.state;
    }
}
