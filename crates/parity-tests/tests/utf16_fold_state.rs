use codemirror_rs::{
    ConfigurationError, EditError,
    utf16::{
        ChangeSet, Compartment, EditorSelection, EditorState, Extension, JsonField, StateConfig,
        StateEffect, Text, TextInput, TransactionChanges, TransactionSpec,
        language::{
            code_folding, fold_effect, fold_json, fold_state, folded_ranges, unfold_effect,
        },
        view::EditorView,
    },
};
use serde_json::Value;

fn fold(from: usize, to: usize) -> StateEffect {
    fold_effect().of(from..to)
}

fn unfold(from: usize, to: usize) -> StateEffect {
    unfold_effect().of(from..to)
}

fn effects(view: &mut EditorView, effects: &[StateEffect]) {
    view.dispatch(&[TransactionSpec {
        effects,
        ..Default::default()
    }])
    .unwrap();
}

fn edit(view: &mut EditorView, wire: &str, user_event: Option<&str>) {
    let changes = ChangeSet::from_json(wire).unwrap();
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&changes)),
        user_event,
        ..Default::default()
    }])
    .unwrap();
}

fn check(state: &EditorState, fixture: &Value, fields: &[JsonField]) {
    let lines: Vec<Vec<u16>> = serde_json::from_value(fixture["lines"].clone()).unwrap();
    let ranges: Vec<[usize; 2]> = serde_json::from_value(fixture["iter"].clone()).unwrap();
    let wire = fixture["wire"].as_str().unwrap();
    let name = fixture["name"].as_str().unwrap();
    assert_eq!(state.text().to_lines(), lines, "{name}");
    assert_eq!(
        state.selection().main().head() as u64,
        fixture["head"].as_u64().unwrap(),
        "{name}"
    );
    let found = folded_ranges(state)
        .iter(0)
        .map(|fold| [fold.from, fold.to])
        .collect::<Vec<_>>();
    assert_eq!(found, ranges, "{name}");
    assert_eq!(
        state.context().field(fold_state()).unwrap().is_some(),
        fixture["installed"].as_bool().unwrap(),
        "{name}"
    );
    assert_eq!(state.to_json_with_fields(fields).unwrap(), wire, "{name}");
}

#[test]
fn lossless_folds_follow_pinned_layer_order_and_mapped_effects() {
    let doc = Text::from_json(r#"["a\ud83d\ude00b\r\n","\ud800x","\udc00qrs"]"#).unwrap();
    let slot = Compartment::new();
    let separator = Extension::from(StateConfig::new(&[124, 124], false));
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([separator.clone(), slot.of(code_folding())]),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let fields = [fold_json("folds")];
    let mut retained = view.state().clone();
    for line in include_str!("fixtures/utf16_fold_state.jsonl").lines() {
        let step: Value = serde_json::from_str(line).unwrap();
        match step["name"].as_str().unwrap() {
            "nested" => {
                effects(&mut view, &[fold(2, 13), fold(2, 8), fold(10, 14)]);
                retained = view.state().clone();
            }
            "existing-is-not-duplicated" => effects(&mut view, &[fold(2, 8)]),
            "queue-before-unfold" => effects(&mut view, &[fold(8, 13), unfold(8, 13)]),
            "unfold-existing" => effects(&mut view, &[unfold(2, 13)]),
            "duplicate-effects-in-one-update" => effects(&mut view, &[fold(2, 13), fold(2, 13)]),
            "cursor-on-edge" => {
                view.dispatch(&[TransactionSpec {
                    selection: Some(&EditorSelection::single(2, 2)),
                    ..Default::default()
                }])
                .unwrap();
            }
            "ordinary-edit" => edit(&mut view, r#"[3,[2,"\ud800\n",""],9]"#, None),
            "delete-opens-intersecting-folds" => {
                edit(&mut view, "[4,[1],10]", Some("delete.selection"))
            }
            "fold-then-clear-at-head" => {
                view.dispatch(&[TransactionSpec {
                    effects: &[fold(2, 8)],
                    selection: Some(&EditorSelection::single(3, 3)),
                    ..Default::default()
                }])
                .unwrap();
            }
            "fold-effect-maps-in-specs" => {
                let changes = ChangeSet::from_json(r#"[2,[0,"\udc00"],12]"#).unwrap();
                view.dispatch(&[
                    TransactionSpec {
                        effects: &[fold(2, 8)],
                        ..Default::default()
                    },
                    TransactionSpec {
                        changes: Some(TransactionChanges::Prepared(&changes)),
                        ..Default::default()
                    },
                ])
                .unwrap();
            }
            "reconfigure-away" => effects(&mut view, &[slot.reconfigure(Extension::default())]),
            "reinstall-empty" => effects(&mut view, &[slot.reconfigure(code_folding())]),
            "retained" => {
                check(&retained, &step, &fields);
                continue;
            }
            "restored" => {
                let restored = EditorState::from_json_with_extensions(
                    &retained.to_json_with_fields(&fields).unwrap(),
                    Extension::group([separator.clone(), code_folding()]),
                    &fields,
                )
                .unwrap();
                check(&restored, &step, &fields);
                continue;
            }
            name => panic!("unknown fixture step {name}"),
        }
        check(view.state(), &step, &fields);
    }
}

#[test]
fn invalid_fold_inputs_cannot_change_the_active_snapshot() {
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd800, 0xd801, 0xdc00]),
        EditorSelection::single(0, 0),
        code_folding(),
    )
    .unwrap();
    let mut view = EditorView::new(state.clone());
    for effect in [fold(1, 1), fold(2, 0), fold(2, 4)] {
        let result = view.dispatch(&[TransactionSpec {
            effects: &[effect],
            ..Default::default()
        }]);
        assert_eq!(
            result.unwrap_err(),
            EditError::Configuration(ConfigurationError::InvalidFieldData)
        );
        assert!(view.state().same_snapshot(&state));
    }
    for endpoints in ["[0]", "[1,0]", "[0,4]", "[0,\"1\"]"] {
        let wire = format!(
            r#"{{"doc":"\ud800\ud801\udc00","selection":{{"ranges":[{{"anchor":0,"head":0}}],"main":0}},"folds":{endpoints}}}"#
        );
        assert!(
            EditorState::from_json_with_extensions(&wire, code_folding(), &[fold_json("folds")])
                .is_err()
        );
    }
}
