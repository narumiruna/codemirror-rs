use std::{
    num::NonZeroUsize,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use codemirror_rs::{
    ConfigurationError, EditError,
    utf16::{
        ChangePermission, ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Facet,
        Precedence, READ_ONLY, StateConfig, StateEffectType, StateField, StateFieldOptions,
        TAB_SIZE, TextInput, TransactionChanges, TransactionSpec,
        commands::delete_char_forward,
        language::{INDENT_UNIT, IndentContext, IndentOptions, IndentStyle},
    },
};
use serde_json::{Value, json};

fn size(columns: usize) -> NonZeroUsize {
    NonZeroUsize::new(columns).unwrap()
}

fn rows(kind: &'static str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/utf16_computed_policies.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

#[test]
fn effect_only_policy_updates_reach_unit_commands_and_observers() {
    let mode = StateEffectType::<bool>::new();
    let field = StateField::<bool>::define_shared(
        |_| Ok(Arc::new(false)),
        {
            let mode = mode.clone();
            move |value, update| {
                let change = update
                    .transaction()
                    .effects
                    .iter()
                    .filter_map(|effect| effect.get(&mode))
                    .next_back();
                Ok(match change {
                    Some(&new) if new != **value => Arc::new(new),
                    _ => value.clone(),
                })
            }
        },
        StateFieldOptions::default(),
    );
    let dynamic = Extension::group([
        READ_ONLY.from_field(field.reader(), |locked| *locked),
        TAB_SIZE.from_field(field.reader(), |locked| size(if *locked { 8 } else { 2 })),
    ]);
    let policy = Compartment::new();
    let lower = Compartment::new();
    let watched = Facet::collect();
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let filter = StateConfig::default().with_change_filter({
        let seen = seen.clone();
        move |state, _| {
            seen.lock()
                .unwrap()
                .push((state.read_only(), state.tab_size()));
            ChangePermission::Allow
        }
    });
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&[0x41, 0xd83d, 0xde00, 0x42]),
        EditorSelection::single(2, 2),
        Extension::group([
            (&field).into(),
            lower.of(StateConfig::default()
                .with_read_only(true)
                .with_tab_size(size(7))),
            policy.of(dynamic.clone().with_precedence(Precedence::High)),
            INDENT_UNIT.of(IndentStyle::parse("\t").unwrap()),
            watched.compute(
                |deps| {
                    deps.read_only();
                    deps.tab_size();
                },
                {
                    let calls = calls.clone();
                    move |cx| {
                        calls.fetch_add(1, Ordering::Relaxed);
                        Ok((cx.read_only()?, cx.tab_size()?))
                    }
                },
            ),
            filter.into(),
        ]),
    )
    .unwrap();
    let start = state.clone();
    let deletion = [ChangeSpec {
        range: 2..3,
        insert: TextInput::Units(&[]),
    }];
    for expected in rows("policy") {
        let name = expected["name"].as_str().unwrap();
        let effects = match name {
            "create" | "direct remove low surrogate" => Vec::new(),
            "lock" | "unchanged lock" => vec![mode.of(true)],
            "unlock" => vec![mode.of(false)],
            "explicit defaults" => vec![
                policy.reconfigure(
                    Extension::group([READ_ONLY.of(false), TAB_SIZE.of(size(4))])
                        .with_precedence(Precedence::High),
                ),
            ],
            "remove defaults" => vec![
                lower.reconfigure(Extension::default()),
                policy.reconfigure(Extension::default()),
            ],
            "restore computed values" => vec![policy.reconfigure(dynamic.clone())],
            _ => panic!("unknown step {name}"),
        };
        let doc_changed = if name == "create" {
            false
        } else {
            let mut spec = TransactionSpec {
                effects: &effects,
                ..Default::default()
            };
            if name == "direct remove low surrogate" {
                spec.changes = Some(TransactionChanges::Specs(&deletion));
            }
            let plan = state.resolve_transaction(&[spec]).unwrap();
            let changed = plan.doc_changed();
            state = plan.apply(&state).unwrap().state;
            changed
        };
        let observed = std::mem::take(&mut *seen.lock().unwrap());
        let plan = delete_char_forward(&state).unwrap();
        let change =
            plan.map(|plan| serde_json::from_str::<Value>(&plan.changes.to_json()).unwrap());
        let indent = IndentContext::new(&state, IndentOptions::default())
            .unwrap()
            .unit();
        assert_eq!(
            json!({
                "kind": "policy", "name": name, "docChanged": doc_changed, "seen": observed,
                "readOnly": state.read_only(), "tab": state.tab_size(), "watched": *state.facet(&watched).unwrap(),
                "calls": calls.load(Ordering::Relaxed), "indent": indent,
                "doc": state.text().to_lines(), "head": state.selection().main().head(), "deletion": change,
            }),
            expected,
            "{name}"
        );
    }
    assert_eq!(start.tab_size(), size(2));
    assert!(!start.read_only());
    assert_eq!(start.text().to_units(), [0x41, 0xd83d, 0xde00, 0x42]);
}

#[test]
fn explicit_empty_separator_precedes_a_literal_and_controls_the_starting_edit() {
    let sep = Compartment::new();
    let raw: Vec<_> = "a||b\r\nc\rd\ne".encode_utf16().collect();
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&raw),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::new(&[0x7c, 0x7c], false).into(),
            sep.of(
                Extension::from(StateConfig::default().with_line_separator(&[]))
                    .with_precedence(Precedence::High),
            ),
        ]),
    )
    .unwrap();
    let next_raw: Vec<_> = "f||g\r\nh".encode_utf16().collect();
    for expected in rows("separator") {
        let name = expected["name"].as_str().unwrap();
        if name == "edit uses starting separator" {
            let changes = [ChangeSpec {
                range: state.text().len()..state.text().len(),
                insert: TextInput::Units(&[0xd, 0xa, 0x7a, 0x7c, 0x7c]),
            }];
            let plan = state
                .resolve_transaction(&[TransactionSpec {
                    effects: &[sep.reconfigure(Extension::default())],
                    changes: Some(TransactionChanges::Specs(&changes)),
                    ..Default::default()
                }])
                .unwrap();
            state = plan.apply(&state).unwrap().state;
        }
        let separator = state
            .config()
            .configured_line_separator()
            .map(|sep| String::from_utf16(sep).unwrap());
        assert_eq!(
            json!({
                "kind": "separator", "name": name, "separator": separator, "lineBreak": state.line_break(),
                "doc": state.text().to_lines(), "inserted": state.to_text(&next_raw).unwrap().to_lines(),
            }),
            expected,
            "{name}"
        );
    }
}

#[test]
fn cyclic_computed_stock_policies_fail_without_publishing_a_state() {
    let read_only = StateField::new(|cx| cx.read_only(), |_, _| Ok(false));
    let result = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        Extension::group([
            (&read_only).into(),
            READ_ONLY.from_field(read_only.reader(), |value| *value),
        ]),
    );
    assert_eq!(
        result.unwrap_err(),
        EditError::Configuration(ConfigurationError::DependencyCycle)
    );
    let tab = StateField::new(|_| Ok(size(2)), |_, update| update.state().tab_size());
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        Extension::group([
            (&tab).into(),
            TAB_SIZE.from_field(tab.reader(), |value| *value),
        ]),
    )
    .unwrap();
    let plan = state
        .resolve_transaction(&[TransactionSpec::default()])
        .unwrap();
    assert!(matches!(
        plan.apply(&state),
        Err(EditError::Configuration(
            ConfigurationError::DependencyCycle
        ))
    ));
    assert_eq!(state.tab_size(), size(2));
}
