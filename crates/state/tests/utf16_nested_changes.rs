use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_state::{
    EditError,
    utf16::{
        ChangePermission, ChangeSet, ChangeSpec, Compartment, EditorSelection, EditorState,
        Extension, StateConfig, Text, TextInput, TransactionChanges as Input, TransactionSpec,
    },
};
use serde_json::{Value, json};

#[test]
fn nested_raw_and_prepared_parts_match_the_pinned_change_geometry() {
    let calls = Arc::new(AtomicUsize::new(0));
    let compartment = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0x41, 0xd83d, 0xde00, 0x42, 0x3a, 0x3a, 0x5a]),
        EditorSelection::single(2, 2),
        Extension::group([
            compartment.of(StateConfig::new(&[0x3a, 0x3a], false)),
            StateConfig::default()
                .with_change_filter({
                    let calls = calls.clone();
                    move |_, _| {
                        calls.fetch_add(1, Ordering::Relaxed);
                        ChangePermission::Allow
                    }
                })
                .into(),
        ]),
    )
    .unwrap();
    let prepared = ChangeSet::from_json(r#"[1,[1,"\udc00"],0,4]"#).unwrap();
    let sequential = ChangeSet::from_json(r#"[3,[1,"y"],4]"#).unwrap();
    let wrong = ChangeSet::of(7, []).unwrap();
    let structured = Text::from_lines(&[&[0x78, 0x3a, 0x3a], &[0xdc00]]).unwrap();
    let raw_sibling = [
        Input::Specs(&[raw(2..2, &[0xd800])]),
        Input::Group(&[]),
        Input::Specs(&[raw(2..2, &[0x6d])]),
        Input::Specs(&[ChangeSpec {
            range: 5..6,
            insert: TextInput::Text(&structured),
        }]),
    ];
    let just_prepared = [
        Input::Group(&[Input::Prepared(&prepared)]),
        Input::Group(&[]),
    ];
    let ordered = [
        Input::Specs(&[raw(0..1, &[0x3c0, 0x3a, 0x3a])]),
        Input::Group(&[
            Input::Prepared(&prepared),
            Input::Group(&[Input::Specs(&[raw(2..4, &[0x42, 0x3a, 0x3a])])]),
        ]),
        Input::Specs(&[raw(1..2, &[0xd801])]),
    ];
    let second = [
        Input::Specs(&[raw(1..2, &[0xd83d, 0xde00])]),
        Input::Group(&[
            Input::Prepared(&sequential),
            Input::Specs(&[raw(8..8, &[0xdc01])]),
        ]),
    ];
    for row in include_str!("fixtures/utf16_nested_changes.jsonl").lines() {
        let expected: Value = serde_json::from_str(row).unwrap();
        let name = expected["name"].as_str().unwrap();
        calls.store(0, Ordering::Relaxed);
        let plan = match name {
            "empty groups" => state.resolve_transaction(&[row_spec(Input::Group(&[
                Input::Group(&[Input::Group(&[])]),
                Input::Group(&[]),
            ]))]),
            "raw siblings are one batch" => {
                state.resolve_transaction(&[row_spec(Input::Group(&raw_sibling))])
            }
            "a prepared set keeps split unchanged sections" => {
                state.resolve_transaction(&[row_spec(Input::Group(&just_prepared))])
            }
            "ordered parts with overlap" => state.resolve_transaction(&[TransactionSpec {
                effects: &[compartment.reconfigure(StateConfig::new(&[0x7c], false))],
                ..row_spec(Input::Group(&ordered))
            }]),
            "later sequential group uses its own base" => state.resolve_transaction(&[
                row_spec(Input::Specs(&[raw(0..0, &[0x78, 0x3a, 0x3a])])),
                TransactionSpec {
                    sequential: true,
                    ..row_spec(Input::Group(&second))
                },
            ]),
            "invalid prepared base" => {
                let result =
                    state.resolve_transaction(&[row_spec(Input::Group(&[Input::Group(&[
                        Input::Specs(&[raw(0..0, &[0x78])]),
                        Input::Prepared(&wrong),
                    ])]))]);
                assert!(matches!(result, Err(EditError::MismatchedLength)));
                assert_eq!(json!(calls.load(Ordering::Relaxed)), expected["calls"]);
                continue;
            }
            _ => panic!("unknown case {name}"),
        }
        .unwrap();
        let doc_changed = plan.doc_changed();
        let wire = plan.changes.to_json();
        let tr = plan.apply(&state).unwrap();
        assert_eq!(
            json!({
                "name": name, "calls": calls.load(Ordering::Relaxed), "wire": wire,
                "doc": tr.state.text().to_lines(), "head": tr.state.selection().main().head(),
                "docChanged": doc_changed, "lineBreak": String::from_utf16(tr.state.line_break()).unwrap(),
            }),
            expected,
            "{name}"
        );
        assert_eq!(tr.inverse.apply(tr.state.text()).unwrap(), *state.text());
    }
}

fn row_spec(changes: Input<'_>) -> TransactionSpec<'_> {
    TransactionSpec {
        changes: Some(changes),
        ..Default::default()
    }
}

fn raw(range: std::ops::Range<usize>, insert: &[u16]) -> ChangeSpec<'_> {
    ChangeSpec {
        range,
        insert: TextInput::Units(insert),
    }
}
