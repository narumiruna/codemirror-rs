use codemirror_rs::{
    Precedence,
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, StateEffect, Text,
        TextInput, TransactionChanges, TransactionSpec,
    },
    view::utf16::{decorations::DecorationKind, placeholder_extension, placeholder_projection},
};
use serde_json::{Value, json};

fn label(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn empty(extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn apply(state: &EditorState, changes: &[ChangeSpec<'_>], effects: &[StateEffect]) -> EditorState {
    state
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(changes)),
            effects,
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

#[test]
fn plain_text_placeholder_matches_pinned_precedence_and_accepted_updates() {
    let slot = Compartment::new();
    let shared = placeholder_extension(label("second"));
    let mut state = empty(slot.of(Extension::group([
        placeholder_extension(label("last")).with_precedence(Precedence::Low),
        shared.clone(),
        shared,
        placeholder_extension(label("")).with_precedence(Precedence::High),
    ])));
    let retained = state.clone();
    let typed = label("typed");
    for line in include_str!("fixtures/view_placeholder_config.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["label"].as_str().unwrap();
        state = match name {
            "multiple" => state,
            "typed" => apply(
                &state,
                &[ChangeSpec {
                    range: 0..0,
                    insert: TextInput::Units(&typed),
                }],
                &[],
            ),
            "replaced" => apply(
                &state,
                &[ChangeSpec {
                    range: 0..5,
                    insert: TextInput::Units(&[]),
                }],
                &[slot.reconfigure(placeholder_extension(label("new")))],
            ),
            "removed" => apply(&state, &[], &[slot.reconfigure(Extension::default())]),
            _ => panic!("unknown fixture step {name}"),
        };
        let projection = placeholder_projection(&state).unwrap();
        assert_eq!(
            json!(
                projection
                    .aria_placeholder
                    .as_deref()
                    .map(String::from_utf16)
                    .map(Result::unwrap)
            ),
            row["aria"],
            "{name}"
        );
        assert_eq!(
            state.text().to_units(),
            label(row["doc"].as_str().unwrap()),
            "{name}"
        );
        let sets: Vec<_> = projection
            .widgets
            .iter()
            .map(|set| {
                let mut ranges = set.iter(0);
                let item = ranges.next().unwrap();
                assert!(ranges.next().is_none());
                let DecorationKind::Widget { widget, spec } = item.value.kind() else {
                    panic!("expected widget")
                };
                assert_eq!(spec.side, 1);
                assert!(!spec.block);
                json!([item.from, item.to, String::from_utf16(widget).unwrap()])
            })
            .collect();
        assert_eq!(json!(sets), row["widgetSets"], "{name}");
    }
    assert_eq!(placeholder_projection(&retained).unwrap().widgets.len(), 2);
}

#[test]
fn exact_label_and_widget_survive_emptying_the_document() {
    let units = [0xd800, 0x0d, 0x0a, 0xdc00];
    let state = empty(placeholder_extension(&units[..]));
    let before = placeholder_projection(&state).unwrap();
    assert_eq!(before.aria_placeholder.as_deref(), Some(units.as_slice()));
    let line_feed = Text::from_lines(&[&[10]]).unwrap();
    let changed = apply(
        &state,
        &[ChangeSpec {
            range: 0..0,
            insert: TextInput::Text(&line_feed),
        }],
        &[],
    );
    assert_eq!(changed.text().line_count(), 1);
    assert!(placeholder_projection(&changed).unwrap().widgets.is_empty());
    let cleared = apply(
        &changed,
        &[ChangeSpec {
            range: 0..1,
            insert: TextInput::Units(&[]),
        }],
        &[],
    );
    let after = placeholder_projection(&cleared).unwrap();
    let a = &before.widgets[0].iter(0).next().unwrap().value;
    let b = &after.widgets[0].iter(0).next().unwrap().value;
    assert!(a.same_instance(b));
    assert_eq!(b.widget_value().unwrap().as_ref(), units);
}
