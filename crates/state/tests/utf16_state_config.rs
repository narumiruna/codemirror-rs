use codemirror_state::{
    EditError, SerializationError, Transaction as ByteTransaction,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, SelectionRange, StateConfig, Text, TextInput,
    },
};
use serde_json::Value;

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn number(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

enum Input {
    Units(Vec<u16>),
    Structured(Text),
}

impl Input {
    fn read(value: &Value) -> Self {
        if let Some(lines) = value["lines"].as_str() {
            Self::Structured(Text::from_json(lines).unwrap())
        } else {
            Self::Units(units(&value["units"]))
        }
    }

    fn as_input(&self) -> TextInput<'_> {
        match self {
            Self::Units(units) => TextInput::Units(units),
            Self::Structured(text) => TextInput::Text(text),
        }
    }
}

fn selection(value: &Value) -> EditorSelection {
    let ranges: Vec<[usize; 2]> = serde_json::from_value(value["ranges"].clone()).unwrap();
    EditorSelection::new(
        ranges
            .into_iter()
            .map(|[anchor, head]| SelectionRange::new(anchor, head))
            .collect(),
        number(&value["main"]),
    )
    .unwrap()
}

fn check_state(actual: &EditorState, expected: &Value, name: &str) {
    assert_eq!(actual.text().to_json(), expected["lines"], "{name}: lines");
    assert_eq!(actual.to_json(), expected["state"], "{name}: state");
}

#[test]
fn retained_input_settings_replay_pinned_state() {
    for row in include_str!("fixtures/utf16_state_config.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let multiple = row["multiple"].as_bool().unwrap();
        if let Some(source) = row["restoreInput"].as_str() {
            let start = EditorState::from_json_with_config(source, StateConfig::new(&[], multiple))
                .unwrap();
            check_state(&start, &row["before"], name);
            let tx = start
                .update_specs(
                    &[ChangeSpec {
                        range: 0..0,
                        insert: TextInput::Units(&[b'x' as u16]),
                    }],
                    None,
                )
                .unwrap();
            check_state(&tx.state, &row["after"], name);
            continue;
        }
        let separator = units(&row["separator"]);
        let config = StateConfig::new(&separator, multiple);
        let initial = Input::read(&row["doc"]);
        let start =
            EditorState::new_with_config(initial.as_input(), selection(&row), config.clone())
                .unwrap();
        check_state(&start, &row["before"], name);
        assert_eq!(start.config(), &config, "{name}");
        if let Input::Units(units) = &initial {
            assert_eq!(start.to_text(units).unwrap(), *start.text(), "{name}");
        }
        let edits = row["specs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|edit| {
                (
                    number(&edit["from"])..number(&edit["to"]),
                    Input::read(&edit["insert"]),
                )
            })
            .collect::<Vec<_>>();
        let specs = edits
            .iter()
            .map(|(range, input)| ChangeSpec {
                range: range.clone(),
                insert: input.as_input(),
            })
            .collect::<Vec<_>>();
        let parsed = start.changes(&specs).unwrap();
        assert_eq!(parsed.to_json(), row["changes"], "{name}: parsed");
        let defaults = EditorState::new(start.text().clone(), start.selection().clone()).unwrap();
        let reparsed = defaults.changes(&specs).unwrap();
        assert_eq!(reparsed.to_json(), row["reparsed"], "{name}: reparsed");

        let explicit = row["explicit"]
            .is_object()
            .then(|| selection(&row["explicit"]));
        let tx = start.update_specs(&specs, explicit.clone()).unwrap();
        let direct = start.update(&parsed, explicit).unwrap();
        assert_eq!(tx.state, direct.state, "{name}");
        assert_eq!(tx.inverse, direct.inverse, "{name}");
        assert!(tx.annotation(ByteTransaction::time_annotation()).is_some());
        assert!(direct.annotations.is_empty());
        check_state(&tx.state, &row["after"], name);
        assert_eq!(tx.state.config(), &config, "{name}");
        assert_eq!(tx.inverse.to_json(), row["inverse"], "{name}");
        assert_eq!(
            tx.state
                .update(&tx.inverse, Some(start.selection().clone()))
                .unwrap()
                .state,
            start,
            "{name}: inverse"
        );
        assert_eq!(
            tx.state
                .to_json_with_line_separator(&[b'<' as u16, b'>' as u16]),
            row["override"],
            "{name}: output override"
        );
        let wire = tx.state.to_json();
        let restored = EditorState::from_json_with_config(&wire, config.clone()).unwrap();
        check_state(&restored, &row["restored"], name);
        assert_eq!(restored.config(), &config, "{name}");
        let codec_only = EditorState::from_json_with_line_separator(&wire, &separator).unwrap();
        assert_eq!(codec_only.config(), &StateConfig::default(), "{name}");
        let follow = units(&row["follow"]);
        let follow = [ChangeSpec {
            range: 0..0,
            insert: TextInput::Units(&follow),
        }];
        let retained = restored.update_specs(&follow, None).unwrap();
        check_state(&retained.state, &row["retained"], name);
        let legacy = codec_only.update_specs(&follow, None).unwrap();
        check_state(&legacy.state, &row["codecOnly"], name);
        assert_eq!(
            tx.state.to_json_with_line_separator(&[]),
            EditorState::new_with_config(
                TextInput::Text(tx.state.text()),
                tx.state.selection().clone(),
                StateConfig::new(&[], multiple),
            )
            .unwrap()
            .to_json(),
            "{name}: empty output override"
        );
    }
}

#[test]
fn all_selection_ranges_use_post_parse_unit_positions_before_collapse() {
    let source = [b'a' as u16, b'|' as u16, b'|' as u16, b'b' as u16];
    let invalid = EditorSelection::new(
        vec![SelectionRange::new(0, 0), SelectionRange::new(4, 4)],
        0,
    )
    .unwrap();
    let wire = r#"{"doc":"a||b","selection":{"ranges":[{"anchor":0,"head":0},{"anchor":4,"head":4}],"main":0}}"#;
    for multiple in [false, true] {
        let config = StateConfig::new(&source[1..3], multiple);
        assert_eq!(
            EditorState::new_with_config(
                TextInput::Units(&source),
                invalid.clone(),
                config.clone()
            ),
            Err(EditError::InvalidSelection)
        );
        assert_eq!(
            EditorState::from_json_with_config(wire, config.clone()),
            Err(SerializationError::Edit(EditError::InvalidSelection))
        );
        let empty = EditorState::new_with_config(
            TextInput::Units(&[]),
            EditorSelection::single(0, 0),
            config,
        )
        .unwrap();
        assert_eq!(
            empty.update_specs(
                &[ChangeSpec {
                    range: 0..0,
                    insert: TextInput::Units(&source)
                }],
                Some(invalid.clone()),
            ),
            Err(EditError::InvalidSelection)
        );
        assert!(empty.text().is_empty());
    }
}
