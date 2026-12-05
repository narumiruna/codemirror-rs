use std::sync::Arc;

use codemirror_rs::{
    autocomplete::utf16::{PickedCompletion, completion_sources_at},
    language::markdown::{
        MarkdownConfig, markdown_completion_source_utf16, markdown_utf16_extension,
        markdown_utf16_with_config,
    },
    utf16::{EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

#[test]
fn pinned_prose_source_keeps_exact_prefixes_and_stock_options() {
    let mut fixture = include_str!("fixtures/markdown_unit_completion.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let catalog = fixture.next().unwrap()["options"].clone();
    let mut retained: Option<Arc<[Arc<PickedCompletion>]>> = None;
    let source = markdown_completion_source_utf16();
    for row in fixture {
        let name = &row["name"];
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let pos = serde_json::from_value(row["pos"].clone()).unwrap();
        let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let mut extensions = vec![if row["disabled"] == true {
            markdown_utf16_with_config(MarkdownConfig {
                complete_html_tags: false,
                ..Default::default()
            })
        } else {
            markdown_utf16_extension()
        }];
        if !separator.is_empty() {
            extensions.push(
                StateConfig::default()
                    .with_line_separator(&separator)
                    .into(),
            );
        }
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(pos, pos),
            Extension::group(extensions),
        )
        .unwrap();
        let sources: Vec<_> = completion_sources_at(&state, pos)
            .unwrap()
            .into_iter()
            .filter(|active| Arc::ptr_eq(active, source))
            .collect();
        assert_eq!(sources.len(), usize::from(row["present"] == true), "{name}");
        let explicit = row["explicit"] == true;
        let Some(active) = sources.first() else {
            assert!(row["result"].is_null(), "{name}");
            continue;
        };
        assert!(Arc::ptr_eq(active, source));
        let actual = active(&state, pos, explicit).unwrap();
        assert_eq!(actual.is_none(), row["result"].is_null(), "{name}");
        let Some(actual) = actual else { continue };
        assert_eq!(json!(actual.from), row["result"]["from"], "{name}");
        assert_eq!(json!(actual.to), row["result"]["to"], "{name}");
        let range = actual.from..actual.to.unwrap();
        assert_eq!(
            json!(state.slice_doc(range.clone()).unwrap()),
            row["result"]["prefix"],
            "{name}"
        );
        assert!(actual.is_valid_for(&state, range.clone()).unwrap());
        let validity = actual.valid_for.as_ref().unwrap();
        for probe in row["result"]["validity"].as_array().unwrap() {
            let units: Vec<u16> = serde_json::from_value(probe[0].clone()).unwrap();
            assert_eq!(
                json!(validity(&units, range.clone(), &state)),
                probe[1],
                "{name}"
            );
        }
        assert!(actual.filter && actual.commit_characters.is_empty());
        if let Some(retained) = &retained {
            assert!(Arc::ptr_eq(retained, &actual.options));
        } else {
            let options: Vec<_> = actual
                .options
                .iter()
                .map(|option| {
                    assert!(option.insert.is_none() && option.snippet.is_none());
                    json!({"label": String::from_utf16(&option.label).unwrap(),
                    "type": String::from_utf16(option.kind.as_ref().unwrap()).unwrap()})
                })
                .collect();
            assert_eq!(json!(options), catalog);
            retained = Some(actual.options);
        }
    }
    assert!(retained.is_some());
}
