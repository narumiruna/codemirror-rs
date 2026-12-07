//! Compare edits on unordered wire ranges, a crossed mapping and an undirectional range.
use codemirror_rs::{
    Assoc, EditError, Transaction,
    commands::bindings::CommandId,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        command_keys::{CommandGeometry, CommandKeyDispatcher, CommandKeyError},
        commands::{CommentTokens, bidi_group_geometry, comment_tokens},
        view::{
            EditorView,
            keymap::{KeyBinding, KeyEvent, KeyPlatform, keymap_input},
        },
    },
    view::bidi::Direction,
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
#[test]
fn editing_keys_keep_wire_order_and_crossed_endpoint_semantics() {
    let doc: Vec<_> = "ab\ncd\nef\ngh\nij".encode_utf16().collect();
    let text = Text::from_units(&doc).unwrap();
    let covered = ChangeSet::of(
        text.len(),
        [Change::new(
            2..7,
            Text::from_units(&[118, 119, 120, 121, 122]).unwrap(),
        )],
    )
    .unwrap();
    let unordered = r#"{"ranges":[{"anchor":7,"head":8},{"anchor":4,"head":5},{"anchor":3,"head":5}],"main":1}"#;
    let selections = [
        EditorSelection::from_json(unordered).unwrap(),
        EditorSelection::single(4, 5)
            .map(&covered, Assoc::Before)
            .unwrap(),
        EditorSelection::new(vec![EditorSelection::undirectional_range(5, 3)], 0).unwrap(),
    ];
    let tokens = Arc::new(CommentTokens {
        line: Some(vec![47, 47]),
        block: Some((vec![47, 42], vec![42, 47])),
    });
    for line in
        include_str!("../../commands/tests/fixtures/projected_motion/selection_edges.jsonl").lines()
    {
        let case: Value = serde_json::from_str(line).unwrap();
        for name in case["ids"].as_array().unwrap() {
            let id = *CommandId::ALL
                .iter()
                .find(|id| name == id.upstream_name())
                .unwrap();
            let tokens = tokens.clone();
            let start = EditorState::new_with_extensions(
                TextInput::Text(&text),
                selections[case["input"].as_u64().unwrap() as usize].clone(),
                Extension::group([
                    comment_tokens(move |_, _| Some(tokens.clone())),
                    StateConfig::new(&[], true).into(),
                    keymap_input(vec![KeyBinding::new("F2", id)]),
                ]),
            )
            .unwrap();
            let mut view = EditorView::new(start.clone());
            let mut horizontal = bidi_group_geometry(&start, |_| Direction::Ltr);
            let outcome = CommandKeyDispatcher::new(KeyPlatform::Linux).dispatch(
                &mut view,
                "editor",
                KeyEvent::new("F2", Default::default()),
                Duration::ZERO,
                CommandGeometry {
                    horizontal: Some(&mut horizontal),
                    ..Default::default()
                },
            );
            if case["result"] == "RangeError" {
                assert!(
                    matches!(
                        outcome,
                        Err(CommandKeyError::Command {
                            error: EditError::InvalidRange,
                            ..
                        })
                    ),
                    "{name}: {line}: {outcome:?}"
                );
                assert!(view.state().same_snapshot(&start));
            } else {
                let key = outcome.unwrap_or_else(|e| panic!("{name}: {line}: {e}"));
                assert_eq!(key.key.handled, case["result"], "{name}: {line}");
                let tx = key.update.map(|u| {
                    let [t] = u.transactions() else {
                        panic!("expected one update")
                    };
                    json!([
                        serde_json::from_str::<Value>(&t.changes().to_json()).unwrap(),
                        t.selection_set(),
                        t.transaction()
                            .annotation(Transaction::user_event_annotation()),
                        t.transaction().scroll_into_view
                    ])
                });
                assert_eq!(json!(tx), case["tx"], "{name}: {line}");
            }
            let s = view.state().selection();
            assert_eq!(
                case["doc"],
                String::from_utf16(&view.state().text().to_units()).unwrap(),
                "{name}"
            );
            assert_eq!(case["main"], s.main_index(), "{name}");
            let ranges: Vec<_> = s
                .ranges()
                .iter()
                .map(|r| {
                    json!([
                        r.from(),
                        r.to(),
                        r.anchor(),
                        r.head(),
                        match r.assoc() {
                            None => 0,
                            Some(Assoc::Before) => -1,
                            Some(Assoc::After) => 1,
                        },
                        r.undirectional()
                    ])
                })
                .collect();
            assert_eq!(case["ranges"], json!(ranges), "{name}: {line}");
        }
    }
}
