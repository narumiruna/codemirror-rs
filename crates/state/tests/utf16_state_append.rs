use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};

use codemirror_state::utf16::{
    ChangePermission, ChangeSpec, EditorSelection, EditorState, SelectionRange, StateConfig,
    StateField, StateFieldOptions, Text, TextInput, TransactionChanges, TransactionSpec,
};
use serde_json::{Value, json};

#[test]
fn append_configuration_order_matches_the_pinned_state() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let field = |name: &'static str| {
        let create = calls.clone();
        let update = calls.clone();
        StateField::define_shared(
            move |state| {
                create.lock().unwrap().push(json!([
                    "create",
                    name,
                    state.text().to_json(),
                    state.selection().ranges().len()
                ]));
                Ok(Arc::new(state.text().len()))
            },
            move |value, step| {
                update.lock().unwrap().push(json!([
                    "update",
                    name,
                    **value,
                    step.state().text().to_json(),
                    step.state().selection().ranges().len()
                ]));
                Ok(value.clone())
            },
            StateFieldOptions::default(),
        )
    };
    let first = field("first");
    let extra = field("extra");
    let common = StateConfig::default().with_change_filter({
        let calls = calls.clone();
        move |_, plan| {
            calls
                .lock()
                .unwrap()
                .push(json!(["filter", "common", plan.changes.to_json()]));
            ChangePermission::Allow
        }
    });
    let base = common
        .clone()
        .with_field(&first)
        .with_tab_size(NonZeroUsize::new(3).unwrap())
        .with_read_only(false);
    let added = common
        .with_field(&extra)
        .with_tab_size(NonZeroUsize::new(7).unwrap())
        .with_read_only(true)
        .with_change_filter({
            let calls = calls.clone();
            move |_, plan| {
                calls
                    .lock()
                    .unwrap()
                    .push(json!(["filter", "more", plan.changes.to_json()]));
                ChangePermission::Allow
            }
        });
    let policy = StateConfig::new(&[u16::from(b'|')], true);
    let bad = StateField::new(
        |_| -> Result<(), _> { panic!("discarded append was evaluated") },
        |_, _| Ok(()),
    );
    let bad = StateConfig::default().with_field(&bad).append();
    let text = Text::from_json(r#"["a😀","\udc00Z"]"#).unwrap();
    let mut state =
        EditorState::new_with_config(TextInput::Text(&text), EditorSelection::single(0, 0), base)
            .unwrap();
    calls.lock().unwrap().clear();
    let selection = EditorSelection::new(
        vec![SelectionRange::new(0, 0), SelectionRange::new(2, 2)],
        1,
    )
    .unwrap();
    let append = vec![added.clone().append(), policy.append(), added.append()];
    let reset = [
        vec![bad, StateConfig::default().with_field(&first).reconfigure()],
        append.clone(),
    ]
    .concat();
    let fixtures = include_str!("fixtures/utf16_state_append.jsonl").lines();
    for ((insert, effects), row) in [
        ("\r\n|", append.as_slice()),
        ("|q", append.as_slice()),
        ("x", reset.as_slice()),
        ("r", &[][..]),
    ]
    .into_iter()
    .zip(fixtures)
    {
        let expected: Value = serde_json::from_str(row).unwrap();
        let units: Vec<_> = insert.encode_utf16().collect();
        let edits = [ChangeSpec {
            range: 0..0,
            insert: TextInput::Units(&units),
        }];
        let plan = state
            .resolve_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&edits)),
                selection: Some(&selection),
                effects,
                ..TransactionSpec::default()
            }])
            .unwrap();
        let next = plan.apply(&state).unwrap().state;
        assert_eq!(
            json!({
                "name": expected["name"], "doc": next.text().to_json(), "selection": next.selection().to_json(),
                "tab": next.tab_size(), "separator": String::from_utf16(next.line_break()).unwrap(),
                "readOnly": next.read_only(), "multiple": next.config().allow_multiple_selections(),
                "fields": [*next.field(&first).unwrap().unwrap(), *next.field(&extra).unwrap().unwrap()],
                "kept": Arc::ptr_eq(&next.field(&first).unwrap().unwrap(), &state.field(&first).unwrap().unwrap()),
                "calls": std::mem::take(&mut *calls.lock().unwrap()),
            }),
            expected
        );
        state = next;
    }
}
