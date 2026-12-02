use std::sync::{Arc, Mutex};

use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{
        ChangePermission, ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Facet,
        Precedence, StateConfig, StateField, StateFieldOptions, TextInput, TransactionChanges,
        TransactionSpec,
    },
};
use serde_json::{Value, json};

#[test]
fn facet_dependencies_and_comparison_match_pinned_state() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let trace = |name| {
        let calls = calls.clone();
        move || calls.lock().unwrap().push(name)
    };
    let setting = Facet::define(
        |values: &[&usize]| values.first().map_or(10, |v| **v),
        |options| options.compare(PartialEq::eq),
    );
    let len = StateField::define_shared(
        |s| Ok(Arc::new(s.text().len())),
        |_, t| Ok(Arc::new(t.state().text().len())),
        StateFieldOptions::default().compare(PartialEq::eq),
    );
    let combine_call = trace("combine");
    let enabled_call = trace("enabled");
    let typed = Facet::define(
        move |values: &[&usize]| {
            combine_call();
            values.iter().map(|v| **v).collect::<Vec<_>>()
        },
        |options| {
            options.compare(PartialEq::eq);
            options.compare_input(PartialEq::eq);
            options.enables(|_| {
                StateConfig::default()
                    .with_change_filter(move |_, _| {
                        enabled_call();
                        ChangePermission::Allow
                    })
                    .into()
            });
        },
    );
    let field_call = trace("field");
    let from_field = typed.from_field(len.reader(), move |n| {
        field_call();
        n % 2
    });
    let setting_call = trace("setting");
    let setting_read = setting.reader();
    let from_setting = typed.compute_many(|deps| deps.facet(&setting_read), {
        let setting_read = setting_read.clone();
        move |s| {
            setting_call();
            Ok(vec![*s.facet(&setting_read)?, 0])
        }
    });
    let doc_call = trace("doc");
    let from_doc = typed.compute(
        |deps| deps.document(),
        move |s| {
            doc_call();
            Ok(s.text().line_count())
        },
    );
    let from_selection = Facet::collect();
    let sel_call = trace("selection");
    let selection = from_selection.compute(
        |deps| deps.selection(),
        move |s| {
            sel_call();
            Ok(s.selection().main().head())
        },
    );
    let relay = Facet::collect();
    let relay_call = trace("relay");
    let typed_read = typed.reader();
    let read = relay.compute(|deps| deps.facet(&typed_read), {
        let typed_read = typed_read.clone();
        move |s| {
            relay_call();
            Ok(s.facet(&typed_read)?.len())
        }
    });
    let slot = Compartment::new();
    let installed = slot.of(Extension::default());
    let length = Extension::from(StateConfig::default().with_field(&len));
    let extensions = Extension::group([
        length.clone(),
        installed.clone(),
        read,
        from_field,
        from_doc,
        selection,
        from_setting.with_precedence(Precedence::High),
    ]);
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd83d, 0xde00, 0xd800]),
        EditorSelection::single(0, 0),
        extensions.clone(),
    )
    .unwrap();
    let cases = [
        (None, false, vec![]),
        (None, false, vec![]),
        (None, true, vec![]),
        (
            Some(ChangeSpec {
                range: 1..2,
                insert: TextInput::Units(&[0xdfff]),
            }),
            false,
            vec![],
        ),
        (
            Some(ChangeSpec {
                range: 3..3,
                insert: TextInput::Units(&[10]),
            }),
            false,
            vec![],
        ),
        (None, false, vec![slot.reconfigure(setting.of(2))]),
        (None, false, vec![slot.reconfigure(setting.of(2))]),
        (None, false, vec![slot.reconfigure(setting.of(4))]),
        (
            None,
            false,
            vec![Extension::group([length, installed]).reconfigure()],
        ),
        (None, false, vec![extensions.reconfigure()]),
    ];
    let rows = include_str!("fixtures/utf16_facet_dependencies.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    assert_eq!(rows.clone().count(), cases.len());
    for (index, ((change, explicit, effects), expected)) in cases.into_iter().zip(rows).enumerate()
    {
        let next = if index == 0 {
            state.clone()
        } else {
            let changes: Vec<_> = change.into_iter().collect();
            state
                .resolve_transaction(&[TransactionSpec {
                    changes: (!changes.is_empty()).then_some(TransactionChanges::Specs(&changes)),
                    selection: explicit.then(|| EditorSelection::single(0, 0)).as_ref(),
                    effects: &effects,
                    ..TransactionSpec::default()
                }])
                .unwrap()
                .apply(&state)
                .unwrap()
                .state
        };
        let value = next.facet(&typed).unwrap();
        let actual = json!({
            "name": expected["name"], "value": {"values": *value},
            "same": Arc::ptr_eq(&value, &state.facet(&typed).unwrap()),
            "selected": *next.facet(&from_selection).unwrap(), "relay": *next.facet(&relay).unwrap(),
            "setting": *next.facet(&setting_read).unwrap(), "calls": std::mem::take(&mut *calls.lock().unwrap()),
        });
        assert_eq!(actual, expected);
        state = next;
    }
}

#[test]
fn empty_collect_provider_can_reuse_the_default_when_installed() {
    let facet = Facet::<usize, Vec<usize>>::collect();
    let start = EditorState::new_with_config(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        StateConfig::default(),
    )
    .unwrap();
    let empty = facet.compute_many(|_| {}, |_| Ok(vec![]));
    let effects = [empty.append()];
    let next = start
        .resolve_transaction(&[TransactionSpec {
            effects: &effects,
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&start)
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &start.facet(&facet).unwrap(),
        &next.facet(&facet).unwrap()
    ));
}

#[test]
fn cycles_between_fields_and_facets_are_reported() {
    let facet = Facet::<usize, Vec<usize>>::collect();
    let read = facet.reader();
    let field = StateField::new(move |s| Ok(s.facet(&read)?.len()), |v, _| Ok(*v));
    let extensions = Extension::group([
        facet.from_field(field.reader(), |v| *v),
        StateConfig::default().with_field(&field).into(),
    ]);
    assert!(matches!(
        EditorState::new_with_extensions(
            TextInput::Units(&[]),
            EditorSelection::single(0, 0),
            extensions
        ),
        Err(EditError::Configuration(
            ConfigurationError::DependencyCycle
        ))
    ));
}
