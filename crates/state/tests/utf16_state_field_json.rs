use std::sync::{Arc, Mutex};

use codemirror_state::{
    ConfigurationError, EditError, SerializationError,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, JsonField, StateConfig, StateField,
        StateFieldOptions, Text, TextInput,
    },
};
use serde_json::{
    Value, json,
    value::{RawValue, to_raw_value},
};

#[test]
fn unit_json_fields_match_pinned_restore_order_and_surrogate_escapes() {
    for line in include_str!("fixtures/utf16_state_field_json.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (create_text, create_tally) = (calls.clone(), calls.clone());
        let text = StateField::define_shared(
            move |state| {
                create_text.lock().unwrap().push(json!([
                    "create text",
                    state.text().to_json(),
                    state.selection().to_json()
                ]));
                Ok(Arc::new(Text::from_json(r#"["\ud800default"]"#).unwrap()))
            },
            |previous, _| Ok(previous.clone()),
            StateFieldOptions::default(),
        );
        let text_reader = text.reader();
        let tally = StateField::new(
            move |state| {
                let text_len = state.field(&text_reader)?.map(|v| v.len());
                create_tally
                    .lock()
                    .unwrap()
                    .push(json!(["create tally", text_len]));
                Ok(17usize)
            },
            |previous, update| Ok(*previous + usize::from(!update.changes().is_empty())),
        );
        let separator = [u16::from(b':'); 2];
        let mut config = StateConfig::new(&separator, row["multiple"] == true);
        for field in row["active"].as_array().unwrap() {
            config = if field == "tally" {
                config.with_field(&tally)
            } else {
                let log = calls.clone();
                config.with_field(text.init(move |state| {
                    log.lock().unwrap().push(json!([
                        "custom text",
                        state.text().to_json(),
                        state.selection().to_json()
                    ]));
                    Ok(Text::from_json(r#"["custom\udc00"]"#).unwrap())
                }))
            };
        }
        let codecs: Vec<JsonField> = row["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|key| {
                let name = key.as_str().unwrap();
                let (encode, decode) = (calls.clone(), calls.clone());
                if name == "tally" {
                    tally.json(
                        name,
                        move |value, state| {
                            let text_len = state.field(&text_reader)?.map(|v| v.len());
                            encode
                                .lock()
                                .unwrap()
                                .push(json!(["encode tally", value, text_len]));
                            Ok(to_raw_value(value).unwrap())
                        },
                        move |raw, state| {
                            let value = serde_json::from_str(raw.get())
                                .map_err(|_| ConfigurationError::InvalidValueType)?;
                            let text_len = state.field(&text_reader)?.map(|v| v.len());
                            decode
                                .lock()
                                .unwrap()
                                .push(json!(["decode tally", value, text_len]));
                            Ok(value)
                        },
                    )
                } else {
                    text.json(
                        name,
                        move |value, state| {
                            encode.lock().unwrap().push(json!([
                                "encode text",
                                value.len(),
                                state.selection().to_json()
                            ]));
                            Ok(RawValue::from_string(value.to_json()).unwrap())
                        },
                        move |raw, state| {
                            decode.lock().unwrap().push(json!([
                                "decode text",
                                raw.get(),
                                state.text().to_json(),
                                state.selection().to_json()
                            ]));
                            Text::from_json(raw.get())
                                .map_err(|_| ConfigurationError::InvalidValueType)
                        },
                    )
                }
            })
            .collect();
        let doc = Text::from_json(row["doc"].as_str().unwrap()).unwrap();
        let selection = EditorSelection::from_json(row["selection"].as_str().unwrap()).unwrap();
        let state =
            EditorState::new_with_config(TextInput::Text(&doc), selection, config.clone()).unwrap();
        assert_eq!(
            state.to_json_with_fields(&codecs).unwrap(),
            row["before"],
            "{name}: before"
        );
        let restored =
            EditorState::from_json_with_fields(row["input"].as_str().unwrap(), config, &codecs)
                .unwrap();
        assert_eq!(
            restored.to_json_with_fields(&codecs).unwrap(),
            row["after"],
            "{name}: restored"
        );
        let edited = restored
            .update_specs(
                &[ChangeSpec {
                    range: 2..2,
                    insert: TextInput::Units(&[0xd800]),
                }],
                None,
            )
            .unwrap();
        assert_eq!(
            edited.state.to_json_with_fields(&codecs).unwrap(),
            row["edited"],
            "{name}: edited"
        );
        assert_eq!(
            json!(*calls.lock().unwrap()),
            row["calls"],
            "{name}: callbacks"
        );
    }
}

#[test]
fn invalid_unit_selection_and_field_names_do_not_call_codecs() {
    let field = StateField::new(|_| Ok(0usize), |previous, _| Ok(*previous));
    let make = |name: &str| {
        field.json(
            name,
            |_, _| panic!("invalid names reached encode"),
            |_, _| panic!("invalid selection reached decode"),
        )
    };
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    assert!(matches!(
        state.to_json_with_fields(&[make("same"), make("same")]),
        Err(SerializationError::InvalidFormat(_))
    ));
    assert!(matches!(
        state.to_json_with_fields(&[make("doc")]),
        Err(SerializationError::InvalidFormat(_))
    ));
    let json =
        r#"{"doc":"\ud800","selection":{"ranges":[{"anchor":0,"head":2}],"main":0},"test":4}"#;
    assert!(matches!(
        EditorState::from_json_with_fields(json, StateConfig::default(), &[make("test")]),
        Err(SerializationError::Edit(EditError::InvalidSelection))
    ));
}
