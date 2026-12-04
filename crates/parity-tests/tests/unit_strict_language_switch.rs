use codemirror_rs::{
    ConfigurationError, EditError,
    language::{
        go::go_syntax_utf16,
        lezer::ParseError,
        lezer_grammar::lezer_syntax_utf16,
        wast::wast_syntax_utf16,
        xml::xml_syntax_utf16,
        yaml::{
            frontmatter_language::utf16::{
                YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
            },
            yaml_syntax_utf16,
        },
    },
    language_data::{
        go_language, json_language, lezer_language, wast_language, xml_language, yaml_language,
    },
    utf16::{
        CandidateFilterResult, Change, ChangeSet, Compartment, EditorSelection, EditorState,
        Extension, StateConfig, Text, TextInput, TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn install(name: &str) -> Extension {
    match name {
        "go" => go_language().configure(Some(true), None).utf16_extension(),
        "json" => json_language()
            .configure(Some(true), None)
            .utf16_extension(),
        "lezer" => lezer_language()
            .configure(Some(true), None)
            .utf16_extension(),
        "wast" => wast_language()
            .configure(Some(true), None)
            .utf16_extension(),
        "xml" => xml_language().configure(Some(true), None).utf16_extension(),
        "yaml" => yaml_language()
            .configure(Some(true), None)
            .utf16_extension(),
        "frontmatter" => {
            let xml = xml_language().configure(Some(true), None);
            YamlUnitFrontmatterLanguage::new(move |source| xml.parse_utf16(source)).extension()
        }
        "bare" => Extension::default(),
        _ => panic!("unknown language {name}"),
    }
}

fn root_name(state: &EditorState, name: &str) -> String {
    match name {
        "go" => go_syntax_utf16(state)
            .unwrap()
            .unwrap()
            .tree()
            .root()
            .name()
            .to_owned(),
        "lezer" => lezer_syntax_utf16(state)
            .unwrap()
            .unwrap()
            .tree()
            .root()
            .name()
            .to_owned(),
        "wast" => wast_syntax_utf16(state)
            .unwrap()
            .unwrap()
            .tree()
            .root()
            .name()
            .to_owned(),
        "xml" => xml_syntax_utf16(state)
            .unwrap()
            .unwrap()
            .tree()
            .root()
            .name()
            .to_owned(),
        "yaml" => yaml_syntax_utf16(state)
            .unwrap()
            .unwrap()
            .tree()
            .root()
            .name()
            .to_owned(),
        "frontmatter" => yaml_frontmatter_syntax_utf16(state)
            .unwrap()
            .unwrap()
            .wrapper
            .root()
            .name()
            .to_owned(),
        _ => panic!("unknown target {name}"),
    }
}

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn failure(phase: &str, error: EditError) -> Value {
    let EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken {
        offset,
        ..
    })) = error
    else {
        panic!("expected a strict syntax rejection: {error:?}");
    };
    json!({"phase": phase, "offset": offset})
}

#[test]
fn first_switch_to_another_language_updates_the_existing_parser_slots() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/unit_strict_language_switch.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let before = text(&row["lines"]);
        let after = text(&row["replacement"]);
        let from = row["from"].as_str().unwrap();
        let to = row["to"].as_str().unwrap();
        let slot = Compartment::new();
        let target = install(to);
        let initial = if row["preinstalled"] == true {
            Extension::group([install(from), target.clone()])
        } else {
            install(from)
        };
        let read_result = if row["readResult"] == true {
            StateConfig::default()
                .with_candidate_filter(|candidate| {
                    candidate.state()?;
                    Ok(CandidateFilterResult::Keep)
                })
                .into()
        } else {
            Extension::default()
        };
        let start = EditorState::new_with_extensions(
            TextInput::Text(&before),
            EditorSelection::single(0, 0),
            Extension::group([slot.of(initial), read_result]),
        )
        .unwrap();
        let retained = start.clone();
        let change =
            ChangeSet::of(before.len(), [Change::new(0..before.len(), after.clone())]).unwrap();
        let result = start.prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&change)),
            effects: &[slot.reconfigure(target)],
            ..TransactionSpec::default()
        }]);
        let outcome = match result {
            Err(error) => failure("prepare", error),
            Ok(candidate) => match candidate.state() {
                Err(error) => {
                    assert_eq!(candidate.apply().unwrap_err(), error);
                    failure("result", error)
                }
                Ok(state) => {
                    let state = state.clone();
                    let result = candidate.apply().unwrap();
                    assert!(result.state.same_snapshot(&state));
                    assert_eq!(result.state.text(), &after);
                    assert_eq!(result.inverse.apply(result.state.text()).unwrap(), before);
                    json!({"root": root_name(&result.state, to)})
                }
            },
        };
        if outcome != row["expected"] {
            mismatches.push(format!("{line}: actual {outcome}"));
        }
        assert!(start.same_snapshot(&retained));
        assert_eq!(start.text(), &before);
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
