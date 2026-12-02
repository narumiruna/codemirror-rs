use std::sync::{Arc, Mutex};

use codemirror_state::utf16::{
    ChangePermission, ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Facet,
    Precedence, StateConfig, StateField, StateFieldOptions, TextInput, TransactionChanges,
    TransactionSpec,
};
use serde_json::{Value, json};

#[test]
fn field_providers_and_precedence_match_pinned_state() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let emit = || {
        let calls = calls.clone();
        move |value: Value| calls.lock().unwrap().push(value)
    };
    let order = Facet::collect();
    let slot = Compartment::new();
    let create = emit();
    let update = emit();
    let provide = emit();
    let filter = emit();
    let f = StateField::define(
        move |state| {
            create(json!(["create", state.text().len()]));
            Ok(1)
        },
        move |value, tr| {
            update(json!(["field update", value]));
            Ok(value + usize::from(!tr.changes().is_empty()))
        },
        StateFieldOptions::default()
            .compare(PartialEq::eq)
            .provide({
                let order = order.clone();
                let slot = slot.clone();
                move |reader| {
                    provide(json!(["provide"]));
                    Extension::group([
                        order.from_field(reader, |value| format!("field:{value}")),
                        slot.of(StateConfig::new(&[b':' as u16; 2], false)),
                        StateConfig::default()
                            .with_change_filter(move |start, _| {
                                filter(json!([
                                    "filter",
                                    String::from_utf16(start.line_break()).unwrap()
                                ]));
                                ChangePermission::Allow
                            })
                            .into(),
                    ])
                }
            }),
    );
    let audit_create = emit();
    let audit_update = emit();
    let audit = StateField::new(
        move |_| {
            audit_create(json!(["audit create"]));
            Ok(0)
        },
        move |n, _| {
            audit_update(json!(["audit update"]));
            Ok(*n)
        },
    );
    let default_call = emit();
    let high_call = emit();
    let default_init = f.init(move |state| {
        default_call(json!(["init", state.text().len()]));
        Ok(9)
    });
    let high_init = f.init(move |state| {
        high_call(json!(["high init", state.text().len()]));
        Ok(50)
    });
    let option = order.of("setting".to_owned());
    let other = order.of("other".to_owned());
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&[b'a' as u16, b':' as u16, b':' as u16, 0xd800]),
        EditorSelection::single(0, 0),
        Extension::group([default_init.clone().into(), (&audit).into(), option.clone()]),
    )
    .unwrap();
    let high = Extension::group([
        Extension::from(default_init).with_precedence(Precedence::Low),
        (&audit).into(),
        option.clone(),
        Extension::from(high_init).with_precedence(Precedence::High),
        other,
    ]);
    let cases = [
        (None, vec![]),
        (Some("::x"), vec![high.reconfigure()]),
        (
            None,
            vec![slot.reconfigure(StateConfig::new(&[b'|' as u16], false))],
        ),
        (
            Some("|y"),
            vec![
                Extension::group([(&audit).into(), option.clone(), (&f).into(), (&f).into()])
                    .reconfigure(),
            ],
        ),
        (
            None,
            vec![Extension::group([(&audit).into(), option]).reconfigure()],
        ),
        (None, vec![Extension::from(&f).append()]),
    ];
    let rows = include_str!("fixtures/utf16_field_provides.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    assert_eq!(rows.clone().count(), cases.len());
    for (index, ((insert, effects), expected)) in cases.into_iter().zip(rows).enumerate() {
        if index != 0 {
            let units: Vec<_> = insert.unwrap_or_default().encode_utf16().collect();
            let changes = [ChangeSpec {
                range: 0..0,
                insert: TextInput::Units(&units),
            }];
            state = state
                .resolve_transaction(&[TransactionSpec {
                    changes: insert.map(|_| TransactionChanges::Specs(&changes)),
                    effects: &effects,
                    ..TransactionSpec::default()
                }])
                .unwrap()
                .apply(&state)
                .unwrap()
                .state;
        }
        assert_eq!(
            json!({
                "name": expected["name"], "doc": state.text().to_json(), "sep": String::from_utf16(state.line_break()).unwrap(),
                "activeSlot": slot.get(&state).is_some(), "value": state.field(&f).unwrap().as_deref(), "order": *state.facet(&order).unwrap(),
                "calls": std::mem::take(&mut *calls.lock().unwrap()),
            }),
            expected
        );
    }
}

#[test]
fn flat_and_json_construction_resolve_provided_settings_before_parsing() {
    let slot = Compartment::new();
    let field = StateField::define(
        |state| Ok(state.text().line_count()),
        |value, _| Ok(*value),
        StateFieldOptions::default().provide({
            let slot = slot.clone();
            move |_| slot.of(StateConfig::new(&[b'|' as u16], false))
        }),
    );
    let config = StateConfig::default().with_field(&field);
    let original = EditorState::new_with_config(
        TextInput::Units(&[0xd800, b'|' as u16, b'A' as u16]),
        EditorSelection::single(0, 0),
        config.clone(),
    )
    .unwrap();
    let restored = EditorState::from_json_with_config(&original.to_json(), config).unwrap();
    assert_eq!(original.text(), restored.text());
    assert_eq!(restored.field(&field).unwrap().as_deref(), Some(&2));
    assert!(slot.get(&restored).is_some());
}
