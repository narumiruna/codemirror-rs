use codemirror_rs::{
    ConfigurationError, EditError,
    utf16::{
        ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateEffect, Text,
        TextInput, TransactionChanges, TransactionSpec,
        view::{
            EditorView,
            drop_cursor::{
                SET_DROP_CURSOR, drop_cursor, drop_cursor_marker, drop_cursor_position,
                set_drop_cursor,
            },
            selection_layers::LayerRect,
        },
    },
};
use serde_json::{Value, json};

fn effect(view: &mut EditorView, effect: StateEffect) {
    view.dispatch(&[TransactionSpec {
        effects: &[effect],
        ..Default::default()
    }])
    .unwrap();
}

fn changes(view: &mut EditorView, wire: &str) {
    let changes = ChangeSet::from_json(wire).unwrap();
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&changes)),
        ..Default::default()
    }])
    .unwrap();
}

fn drag(view: &mut EditorView, hit: Option<usize>, row: &Value) {
    let change = set_drop_cursor(view.state(), hit).unwrap();
    assert_eq!(
        json!(usize::from(change.is_some())),
        row["accepted"],
        "{}",
        row["name"]
    );
    if let Some(change) = change {
        effect(view, change);
    }
}

#[test]
fn drop_cursor_tracks_exact_units_and_retains_hidden_targets() {
    let text = Text::from_json(r#"["a\ud83d\ude00z\r\n","\ud800q","\udc00"]"#).unwrap();
    let slot = Compartment::new();
    let start = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(2, 2),
        slot.of(drop_cursor()),
    )
    .unwrap();
    let mut view = EditorView::new(start);
    let mut retained = None;
    for line in include_str!("fixtures/utf16_drop_cursor.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        match name {
            "initial" => (),
            "surrogate-interior" | "same-target" => drag(&mut view, Some(2), &row),
            "insertion-sticks-before" => changes(&mut view, r#"[2,[0,"\ud800\n",""],9]"#),
            "move-to-inserted-break" => drag(&mut view, Some(4), &row),
            "delete-through-target" => changes(&mut view, "[1,[4],9]"),
            "hidden-missing-measurement" => changes(&mut view, r#"[10,[0,"!"]]"#),
            "restore-measurement" => changes(&mut view, r#"[10,[0,"?"],1]"#),
            "leave-clears" | "leave-empty" => drag(&mut view, None, &row),
            "temporarily-reacquire" => {
                drag(&mut view, Some(2), &row);
                retained = Some(view.state().clone());
            }
            "disable-removes" => effect(&mut view, slot.reconfigure(Extension::default())),
            "disabled-ignores-hit" => drag(&mut view, Some(1), &row),
            "reenable-empty" => effect(&mut view, slot.reconfigure(drop_cursor())),
            _ => panic!("unknown fixture step {name}"),
        }
        assert_eq!(
            json!(view.state().text().to_lines()),
            row["lines"],
            "{name}"
        );
        assert_eq!(
            json!(view.state().selection().main().head()),
            row["head"],
            "{name}"
        );
        let measured = drop_cursor_marker(view.state(), |pos| {
            assert!(pos <= view.state().text().len());
            (name != "hidden-missing-measurement").then_some(LayerRect {
                left: 10.0 * pos as f64,
                right: 10.0 * pos as f64,
                top: 2.0,
                bottom: 13.0,
            })
        });
        let frame = measured.map_or_else(
            || {
                if drop_cursor_position(view.state()).is_some() {
                    json!("hidden")
                } else {
                    Value::Null
                }
            },
            |mark| {
                assert_eq!(mark.class, "cm-dropCursor");
                assert_eq!(mark.width, None);
                json!([mark.left as i64, mark.top as i64, mark.height as i64])
            },
        );
        assert_eq!(frame, row["frame"], "{name}");
    }
    assert_eq!(drop_cursor_position(&retained.unwrap()), Some(2));
}

#[test]
fn drop_effects_validate_and_map_across_specs_before_publication() {
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[b'A' as u16, 0xd800, 0xdc00]),
        EditorSelection::single(0, 0),
        drop_cursor(),
    )
    .unwrap();
    let mut view = EditorView::new(state.clone());
    assert!(matches!(
        set_drop_cursor(view.state(), Some(4)),
        Err(EditError::InvalidRange)
    ));
    let invalid = SET_DROP_CURSOR.of(Some(4));
    assert_eq!(
        view.dispatch(&[TransactionSpec {
            effects: &[invalid],
            ..Default::default()
        }])
        .unwrap_err(),
        EditError::Configuration(ConfigurationError::InvalidFieldData)
    );
    assert!(view.state().same_snapshot(&state));
    let changes = ChangeSet::from_json(r#"[2,[0,"\ud800"],1]"#).unwrap();
    view.dispatch(&[
        TransactionSpec {
            effects: &[SET_DROP_CURSOR.of(Some(2))],
            ..Default::default()
        },
        TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            ..Default::default()
        },
    ])
    .unwrap();
    assert_eq!(drop_cursor_position(view.state()), Some(2));
}
