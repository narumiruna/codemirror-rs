use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};

use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{
        ChangePermission, ChangeSpec, Compartment, EditorSelection, EditorState, Extension,
        Precedence, StateConfig, StateField, StateFieldOptions, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json, value::to_raw_value};

#[test]
fn grouped_compartments_and_precedence_match_pinned_state() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let filter = |name| {
        let sink = trace.clone();
        StateConfig::default().with_change_filter(move |_, plan| {
            sink.lock()
                .unwrap()
                .push(json!([name, plan.changes.to_json()]));
            ChangePermission::Allow
        })
    };
    let shared = Extension::from(filter("shared"));
    let first = StateField::define_shared(
        |_| Ok(Arc::new(())),
        |old, _| Ok(old.clone()),
        StateFieldOptions::default(),
    );
    let label = StateField::new(|_| Ok("default".to_owned()), |old, _| Ok(old.clone()));
    let set_label = |value: &'static str| {
        StateConfig::default().with_field(label.init(move |_| Ok(value.to_owned())))
    };
    let base = Extension::group([
        filter("base").into(),
        StateConfig::new(&[b':' as u16; 2], false)
            .with_tab_size(NonZeroUsize::new(3).unwrap())
            .with_field(&first)
            .into(),
    ]);
    let inside = Extension::group([filter("inside").into(), set_label("inside").into()]);
    let inside_next = Extension::group([
        filter("next-inside").into(),
        set_label("next-inside").into(),
    ]);
    let inner = Compartment::new();
    let outer = Compartment::new();
    let original = Extension::group([
        filter("outer").into(),
        StateConfig::default()
            .with_tab_size(NonZeroUsize::new(7).unwrap())
            .with_read_only(true)
            .into(),
        inner.of(inside.clone()),
    ]);
    let changed = Extension::group([
        filter("higher").into(),
        shared.clone(),
        StateConfig::new(&[b'|' as u16], false)
            .with_tab_size(NonZeroUsize::new(8).unwrap())
            .into(),
        set_label("replacement").into(),
    ])
    .with_precedence(Precedence::High);
    let outer_slot = outer.of(original.clone());
    let all = Extension::group([
        shared.with_precedence(Precedence::Low),
        base.clone(),
        outer_slot.clone(),
    ]);
    let text = Text::from_json(r#"["a😀","\ud800z"]"#).unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(2, 2),
        all.clone(),
    )
    .unwrap();
    let cases = [
        (None, vec![]),
        (Some("::x"), vec![inner.reconfigure(inside_next.clone())]),
        (Some("||q"), vec![outer.reconfigure(changed.clone())]),
        (Some("|n"), vec![]),
        (
            None,
            vec![
                Extension::group([base.clone(), outer_slot.clone(), outer_slot.clone()])
                    .reconfigure(),
            ],
        ),
        (None, vec![Extension::group([base.clone()]).reconfigure()]),
        (None, vec![outer_slot.clone().append()]),
        (
            None,
            vec![
                Extension::group([base]).reconfigure(),
                outer.reconfigure(changed.clone()),
                outer_slot.append(),
            ],
        ),
    ];
    let names = [
        ("original", original),
        ("changed", changed),
        ("inside", inside),
        ("insideNext", inside_next),
    ];
    let get = |slot: &Compartment, state: &EditorState| {
        slot.get(state).map(|ext| {
            names
                .iter()
                .find_map(|(name, value)| (ext == value).then_some(*name))
                .unwrap()
        })
    };
    let mut rows = include_str!("fixtures/utf16_extension_graph.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let check = |next: &EditorState, old: &EditorState, row: &Value| {
        assert_eq!(
            json!({
                "name": row["name"], "doc": next.text().to_json(), "selection": next.selection().to_json(),
                "tab": next.tab_size(), "sep": String::from_utf16(next.line_break()).unwrap(), "readOnly": next.read_only(),
                "outer": get(&outer, next), "inner": get(&inner, next), "field": next.field(&label).unwrap().as_deref(),
                "kept": Arc::ptr_eq(&next.field(&first).unwrap().unwrap(), &old.field(&first).unwrap().unwrap()),
                "calls": std::mem::take(&mut *trace.lock().unwrap()),
            }),
            {
                let mut expected = row.clone();
                expected.as_object_mut().unwrap().remove("input");
                expected
            }
        );
    };
    for (index, (insert, effects)) in cases.into_iter().enumerate() {
        let row = rows.next().unwrap();
        if index == 0 {
            check(&state, &state, &row);
            continue;
        }
        let units: Vec<_> = insert.unwrap_or_default().encode_utf16().collect();
        let changes = [ChangeSpec {
            range: 0..0,
            insert: TextInput::Units(&units),
        }];
        let next = state
            .resolve_transaction(&[TransactionSpec {
                changes: insert.map(|_| TransactionChanges::Specs(&changes)),
                effects: &effects,
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply(&state)
            .unwrap()
            .state;
        check(&next, &state, &row);
        state = next;
    }
    let row = rows.next().unwrap();
    let codec = label.json(
        "label",
        |value, _| Ok(to_raw_value(value).unwrap()),
        |value, _| {
            serde_json::from_str(value.get()).map_err(|_| ConfigurationError::InvalidValueType)
        },
    );
    let restored =
        EditorState::from_json_with_extensions(row["input"].as_str().unwrap(), all, &[codec])
            .unwrap();
    check(&restored, &state, &row);
    assert!(rows.next().is_none());
}

#[test]
fn distinct_instances_of_one_compartment_are_an_atomic_error() {
    let slot = Compartment::new();
    let initial = slot.of(StateConfig::default());
    let start = EditorState::new_with_extensions(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(0, 0),
        initial.clone(),
    )
    .unwrap();
    let bad = Extension::group([initial.clone(), slot.of(StateConfig::default())]).reconfigure();
    let tr = start
        .resolve_transaction(&[TransactionSpec {
            effects: &[bad],
            ..TransactionSpec::default()
        }])
        .unwrap();
    assert!(matches!(
        tr.apply(&start),
        Err(EditError::Configuration(
            ConfigurationError::DuplicateCompartment
        ))
    ));
    assert!(slot.get(&start).is_some());
    let same_instance =
        Extension::group([initial.clone().with_precedence(Precedence::Low), initial]).reconfigure();
    let next = start
        .resolve_transaction(&[TransactionSpec {
            effects: &[same_instance],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&start)
        .unwrap()
        .state;
    assert!(slot.get(&next).is_some());
    assert_eq!(next.text(), start.text());
}
