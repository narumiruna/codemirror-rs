use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    EditorSelection, EditorState, Text,
    language::markdown::{
        MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
        markdown_with_parser,
    },
    language_data::json_language,
    setup::basic_setup,
    view::keymap::{KeyEvent, KeyPlatform},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

#[test]
fn keys_use_markdown_at_the_opening_prefix_and_fall_through_in_json() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/markdown_json_prefix_keys.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let source = case["source"].as_str().unwrap();
        let text = if let Some(lines) = case["storedLines"].as_array() {
            let lines: Vec<_> = lines.iter().map(|line| line.as_str().unwrap()).collect();
            Text::from_lines(&lines)
        } else {
            Text::new(source)
        };
        let markdown = markdown_with_parser(
            MarkdownConfig {
                add_keymap: case["addKeymap"].as_bool().unwrap(),
                ..Default::default()
            },
            MarkdownParserConfig {
                code_languages: Some(MarkdownCodeLanguages::Configured {
                    resolve: Arc::new(|name| {
                        (name == "json").then(|| MarkdownCodeParser::Json(json_language().clone()))
                    }),
                    fallback: None,
                }),
                ..Default::default()
            },
        );
        for probe in case["probes"].as_array().unwrap() {
            let at = byte(&probe["at"]);
            let key = probe["key"].as_str().unwrap();
            let label = format!("{name} / {} / {key}", probe["location"]);
            let state = EditorState::create_from_text(
                text.clone(),
                Some(EditorSelection::single(at, at)),
                markdown.clone(),
            )
            .unwrap();
            let regions: Vec<_> = json_language()
                .find_regions(&state)
                .into_iter()
                .map(|range| [range.start, range.end])
                .collect();
            assert_eq!(json!(regions), case["regions"], "{label}");
            let mut editor = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
            let result = editor
                .key_event_with(
                    KeyEvent::new(key, Default::default()),
                    Duration::ZERO,
                    (),
                    Default::default(),
                )
                .unwrap();
            assert!(result.key.handled, "{label}");
            let state = editor.view().state();
            let (output, head) = (state.text().as_str(), state.selection().main().head());
            if (output, head) != (probe["output"].as_str().unwrap(), byte(&probe["head"])) {
                mismatches.push(format!(
                    "{label}: expected {} @ {}, got {output:?} @ {head}",
                    probe["output"], probe["head"],
                ));
            }
            assert_eq!(editor.view().undo_depth(), 1, "{label}");
            assert_eq!(editor.view_mut().undo(), Some(()), "{label}");
            let restored = editor.view().state();
            assert_eq!(restored.text(), &text, "{label}");
            assert_eq!(restored.selection().main().head(), at, "{label}");
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}
