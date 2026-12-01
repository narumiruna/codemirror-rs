use std::sync::Arc;

use codemirror_rs::{
    Assoc, EditorState, Extension, LINE_SEPARATOR, Text,
    language::{
        LanguageData,
        markdown::{MarkdownCodeLanguages, MarkdownParserConfig, markdown_with_parser},
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{NativeLanguage, yaml_language},
};
use serde_json::{Value, json};

#[test]
fn lr_data_routing_accepts_stored_endpoints_after_a_content_cr() {
    for row in include_str!("fixtures/lr_data_structured_text.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let yaml = yaml_language();
        let support = match mode {
            "standalone" => yaml.extension(),
            "markdown" => markdown_with_parser(
                Default::default(),
                MarkdownParserConfig {
                    code_languages: Some(MarkdownCodeLanguages::Resolve(Arc::new(|name| {
                        (name == "yaml").then_some(NativeLanguage::Yaml)
                    }))),
                    ..Default::default()
                },
            ),
            "frontmatter" => YamlFrontmatterLanguage::new(NativeLanguage::Yaml)
                .state_field(Extension::default())
                .extension(),
            _ => panic!("unknown language route {mode}"),
        };
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let state = EditorState::create_from_text(
            Text::from_lines(&lines),
            None,
            Extension::group([
                support,
                LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()),
                yaml.data(LanguageData::default().with("wordChars", "@")),
            ]),
        )
        .unwrap();
        for probe in row["probes"].as_array().unwrap() {
            let byte = probe[0].as_u64().unwrap().try_into().unwrap();
            let side = if probe[1] == -1 {
                Assoc::Before
            } else {
                Assoc::After
            };
            let words = state.language_data_at::<&str>("wordChars", byte, side);
            assert_eq!(json!(words), probe[2], "{mode} {byte} {side:?}");
            assert_eq!(
                json!(yaml.is_active_at(&state, byte, side)),
                probe[3],
                "{mode} {byte} {side:?}"
            );
        }
    }
}
