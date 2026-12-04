use codemirror_rs::{
    language::{java::JavaTop, yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage},
    language_data::{go_language, java_language, json_language, lezer_language, wast_language},
    utf16::{
        EditorSelection, EditorState, Extension, Text, TextInput, TransactionSpec,
        close_brackets::{close_brackets, insert_bracket},
    },
};
use serde_json::{Value, json};

fn extension(kind: &str) -> Extension {
    match kind {
        "go" => go_language().utf16_extension(),
        "lezer" => lezer_language().utf16_extension(),
        "json" => json_language().utf16_extension(),
        "wast" => wast_language().utf16_extension(),
        "java-program" => java_language().utf16_extension(),
        "java-class-content" => java_language()
            .configure(Some(JavaTop::ClassContent), None, None)
            .utf16_extension(),
        "frontmatter-json" => YamlUnitFrontmatterLanguage::new(|source| {
            json_language().parse_utf16(&Text::from_lines(&[source]).unwrap())
        })
        .extension(),
        "frontmatter-lezer" => YamlUnitFrontmatterLanguage::new(|source| {
            lezer_language().parse_utf16(&Text::from_lines(&[source]).unwrap())
        })
        .extension(),
        _ => panic!("unknown unit language: {kind}"),
    }
}

#[test]
fn quote_input_uses_the_active_lr_unit_tree() {
    for line in include_str!("fixtures/unit_lr_quotes.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let document =
            Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let quote: Vec<u16> = serde_json::from_value(row["quote"].clone()).unwrap();
        let kind = row["kind"].as_str().unwrap();
        for mixed in [false, true] {
            let mut extensions = vec![extension(kind), close_brackets()];
            if mixed {
                extensions.extend(
                    row["competing"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|kind| extension(kind.as_str().unwrap())),
                );
            }
            let state = EditorState::new_with_extensions(
                TextInput::Text(&document),
                EditorSelection::single(0, 0),
                Extension::group(extensions),
            )
            .unwrap();
            for (at, expected) in row["results"].as_array().unwrap().iter().enumerate() {
                let selection = EditorSelection::single(at, at);
                let selected = state
                    .resolve_transaction(&[TransactionSpec {
                        selection: Some(&selection),
                        ..Default::default()
                    }])
                    .unwrap()
                    .apply(&state)
                    .unwrap()
                    .state;
                let changes =
                    insert_bracket(&selected, &quote)
                        .unwrap()
                        .map_or(Value::Null, |plan| {
                            let changes: Value =
                                serde_json::from_str(&plan.changes.to_json()).unwrap();
                            let selection: Value =
                                serde_json::from_str(&plan.selection.unwrap().to_json()).unwrap();
                            json!({"changes": changes, "selection": selection})
                        });
                assert_eq!(
                    &changes, expected,
                    "{kind} mixed={mixed} quote={quote:?} at {at}"
                );
            }
        }
    }
}
