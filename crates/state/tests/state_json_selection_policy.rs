//! Replay configured JSON restoration in @codemirror/state 6.7.6.

use codemirror_state::{
    ALLOW_MULTIPLE_SELECTIONS, ConfigurationError, EditError, EditorState, Extension,
    LINE_SEPARATOR, Precedence, SerializationError, StateField, Transaction,
};
use serde_json::{Value, json};

#[test]
fn restored_fields_see_the_configured_initial_selection() {
    for line in include_str!("fixtures/state_json_selection_policy.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let field = StateField::define_shared(
            |state| {
                Ok(json!({"source": "create", "selection": state.selection().to_json()}).into())
            },
            |previous, _| Ok(previous.clone()),
            Default::default(),
        );
        let codec = field.json(
            "field",
            |value, _| Ok(value.clone()),
            |source, state| Ok(json!({"source": source, "selection": state.selection().to_json()})),
        );
        let policy = row["policy"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, value)| {
                ALLOW_MULTIPLE_SELECTIONS
                    .of(value.as_bool().unwrap())
                    .with_precedence(if i == 0 {
                        Precedence::Highest
                    } else {
                        Precedence::Default
                    })
            });
        let extension = Extension::group(policy.chain([field.extension()]));
        let mut state =
            EditorState::from_json_with_fields(&row["wire"], extension, &[codec]).unwrap();
        assert_eq!(state.text().as_str(), row["wire"]["doc"], "{id}: raw text");
        assert_eq!(
            state.selection().to_json(),
            row["selection"],
            "{id}: initial selection"
        );
        assert_eq!(
            *state.context().field(&field).unwrap().unwrap(),
            row["field"],
            "{id}: initialized field"
        );
        state.update(Transaction::default()).unwrap();
        assert_eq!(
            state.selection().to_json(),
            row["nextSelection"],
            "{id}: next selection"
        );
    }
}

#[test]
fn raw_restore_keeps_bytes_and_requires_opt_in_for_multiple_ranges() {
    let wire = json!({
        "doc": "a|b\r\nc", "selection": {"ranges": [{"anchor": 1, "head": 1}, {"anchor": 5, "head": 5}], "main": 1},
    });
    let separator = LINE_SEPARATOR.compute(|_| Ok("|".into()));
    let state = EditorState::from_json_with_fields(&wire, separator.clone(), &[]).unwrap();
    assert_eq!(state.to_json()["doc"], wire["doc"]);
    assert_eq!(
        state.selection().to_json(),
        json!({"ranges": [{"anchor": 5, "head": 5}], "main": 0})
    );
    assert_eq!(state.line_break(), "|");

    let extension = Extension::group([separator, ALLOW_MULTIPLE_SELECTIONS.of(true)]);
    let state = EditorState::from_json_with_fields(&wire, extension, &[]).unwrap();
    assert_eq!(state.to_json(), wire);
    assert_eq!(state.line_break(), "|");
}

#[test]
fn restore_validates_discarded_ranges_before_running_field_initializers() {
    let wire = json!({
        "doc": "a😀z", "selection": {"ranges": [{"anchor": 2, "head": 2}, {"anchor": 5, "head": 5}], "main": 1},
    });
    let field = StateField::new(
        |_| -> Result<(), ConfigurationError> { panic!("invalid selection") },
        |_, _| Ok(()),
    );
    let extension = Extension::group([ALLOW_MULTIPLE_SELECTIONS.of(false), field.extension()]);
    assert!(matches!(
        EditorState::from_json_with_fields(&wire, extension, &[]),
        Err(SerializationError::Edit(EditError::InvalidSelection))
    ));
}

#[test]
fn raw_restore_rejects_a_dynamic_initial_selection_policy() {
    let wire =
        json!({"doc": "abc", "selection": {"ranges": [{"anchor": 1, "head": 1}], "main": 0}});
    let extension = ALLOW_MULTIPLE_SELECTIONS.compute(|_| Ok(false));
    assert!(matches!(
        EditorState::from_json_with_fields(&wire, extension, &[]),
        Err(SerializationError::Edit(EditError::Configuration(
            ConfigurationError::DynamicInitialPolicy
        )))
    ));
}
