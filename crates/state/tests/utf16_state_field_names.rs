use codemirror_state::{
    ConfigurationError, SerializationError,
    utf16::{
        EditorSelection, EditorState, StateConfig, StateContext, StateEffectType, StateField, Text,
        TextInput, TransactionSpec, read_json_string, write_json_string,
    },
};
use serde_json::{Value, value::RawValue};

#[test]
fn exact_utf16_field_names_match_the_pin_through_restore_and_effects() {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/utf16_state_field_names.jsonl")).unwrap();
    let keys: Vec<Vec<u16>> = serde_json::from_value(row["keys"].clone()).unwrap();
    let additions: Vec<(usize, Vec<u16>)> = serde_json::from_value(row["effects"].clone()).unwrap();
    let append = StateEffectType::new();
    let effects: Vec<_> = additions
        .into_iter()
        .map(|value| append.of(value))
        .collect();
    let mut config = StateConfig::default();
    let mut codecs = Vec::new();
    for (index, key) in keys.into_iter().enumerate() {
        let append = append.clone();
        let field = StateField::new(
            |_| panic!("expected a caller or JSON initializer"),
            move |previous: &Option<Vec<u16>>, update| {
                let mut value = previous.clone();
                for (target, suffix) in update
                    .transaction()
                    .effects
                    .iter()
                    .filter_map(|effect| effect.get(&append))
                {
                    if *target == index {
                        value.get_or_insert_with(Vec::new).extend_from_slice(suffix);
                    }
                }
                Ok(value)
            },
        );
        config = config.with_field(
            field.init(move |_| Ok(Some(format!("caller{index}").encode_utf16().collect()))),
        );
        let encode = |value: &Option<Vec<u16>>, _: &StateContext<'_>| {
            let mut json = String::new();
            if let Some(units) = value {
                write_json_string(&mut json, units.iter().copied()).unwrap();
            } else {
                json.push_str("null");
            }
            Ok(RawValue::from_string(json).unwrap())
        };
        let decode = |raw: &RawValue, _: &StateContext<'_>| match raw.get() {
            "null" => Ok(None),
            json => read_json_string(json)
                .map(Some)
                .map_err(|_| ConfigurationError::InvalidValueType),
        };
        codecs.push(if key == [0xfffd] {
            field.json("�", encode, decode)
        } else {
            field.json_units(key, encode, decode)
        });
    }
    let doc: Vec<_> = "a😀".encode_utf16().collect();
    let start = EditorState::new_with_config(
        TextInput::Units(&doc),
        EditorSelection::single(2, 2),
        config.clone(),
    )
    .unwrap();
    assert_eq!(start.to_json_with_fields(&codecs).unwrap(), row["before"]);

    let input = row["input"].as_str().unwrap();
    for restored in [
        EditorState::from_json_with_fields(input, config.clone(), &codecs).unwrap(),
        EditorState::from_json_with_extensions(input, config.into(), &codecs).unwrap(),
    ] {
        assert_eq!(
            restored.to_json_with_fields(&codecs).unwrap(),
            row["restored"]
        );
        let edited = restored
            .resolve_transaction(&[TransactionSpec {
                effects: &effects,
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply(&restored)
            .unwrap()
            .state;
        assert_eq!(edited.to_json_with_fields(&codecs).unwrap(), row["edited"]);
    }

    let wire = row["edited"].as_str().unwrap();
    let round_trip =
        EditorState::from_json_with_fields(wire, StateConfig::default(), &codecs).unwrap();
    assert_eq!(round_trip.to_json_with_fields(&codecs).unwrap(), wire);
}

#[test]
fn unit_field_names_reject_reserved_names_and_exact_duplicates() {
    let field = StateField::new(|_| Ok(()), |_, _| Ok(()));
    let encode = |_: &(), _: &StateContext<'_>| panic!("invalid names reached encode");
    let decode = |_: &RawValue, _: &StateContext<'_>| panic!("invalid names reached decode");
    let units = |name: &[u16]| field.json_units(name, encode, decode);
    let config = StateConfig::default().with_field(&field);
    let state = EditorState::new_with_config(
        TextInput::Text(&Text::default()),
        EditorSelection::single(0, 0),
        config.clone(),
    )
    .unwrap();
    let input = r#"{"doc":"","selection":{"ranges":[{"anchor":0,"head":0}],"main":0},"\ud800":null,"😀":null}"#;
    for codecs in [
        vec![units(&"doc".encode_utf16().collect::<Vec<_>>())],
        vec![units(&"selection".encode_utf16().collect::<Vec<_>>())],
        vec![units(&[0xd800]), units(&[0xd800])],
        vec![field.json("😀", encode, decode), units(&[0xd83d, 0xde00])],
    ] {
        let error = SerializationError::InvalidFormat("unit state field names");
        assert_eq!(state.to_json_with_fields(&codecs).unwrap_err(), error);
        assert_eq!(
            EditorState::from_json_with_fields(input, config.clone(), &codecs).err(),
            Some(error),
        );
    }
}
