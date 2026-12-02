use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    language::{
        IndentOptions, get_indentation,
        lezer::{INDENT, LrIndentStrategy},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_with_parser,
        },
    },
    language_data::{NativeLanguage, json_language},
    setup::basic_setup,
    view::keymap::{KeyEvent, KeyPlatform},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/markdown_json_overlay_indent.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn state(case: &Value, at: usize, configured: bool) -> EditorState {
    let parser = if configured {
        let json = if case["rootIndent"].is_number() {
            let column = byte(&case["rootIndent"]);
            let rule: LrIndentStrategy = Arc::new(move |_| Some(column));
            json_language().with_node_props(&[
                INDENT.add(move |row| row.is("JsonText").then(|| Some(rule.clone())))
            ])
        } else {
            json_language().clone()
        };
        MarkdownCodeLanguages::Configured {
            resolve: Arc::new(move |name| {
                (name == "json").then(|| MarkdownCodeParser::Json(json.clone()))
            }),
            fallback: None,
        }
    } else {
        MarkdownCodeLanguages::Resolve(Arc::new(|name| {
            (name == "json").then_some(NativeLanguage::Json)
        }))
    };
    let markdown = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(parser),
            ..Default::default()
        },
    );
    let lines = if case["lineBreak"] == "\r\n" {
        LINE_SEPARATOR.of("\r\n".into())
    } else {
        Extension::default()
    };
    let text = if let Some(stored) = case["storedLines"].as_array() {
        let stored: Vec<_> = stored.iter().map(|line| line.as_str().unwrap()).collect();
        Text::from_lines(&stored)
    } else {
        Text::new(case["source"].as_str().unwrap())
    };
    EditorState::create_from_text(
        text,
        Some(EditorSelection::single(at, at)),
        Extension::group([markdown, lines]),
    )
    .unwrap()
}

#[test]
fn json_indent_reaches_eligible_quote_gaps() {
    let mut mismatches = Vec::new();
    for case in cases() {
        let name = case["name"].as_str().unwrap();
        for configured in [false, true] {
            if !configured && case["rootIndent"].is_number() {
                continue;
            }
            let state = state(&case, 0, configured);
            let regions: Vec<_> = json_language()
                .find_regions(&state)
                .into_iter()
                .map(|range| [range.start, range.end])
                .collect();
            assert_eq!(json!(regions), case["regions"], "{name}: mount regions");
            for probe in case["probes"].as_array().unwrap() {
                let at = byte(&probe["at"]);
                for (brk, expected) in [(None, &probe["column"]), (Some(at), &probe["simulated"])] {
                    let actual = get_indentation(
                        &state,
                        at,
                        IndentOptions {
                            simulate_break: brk,
                            ..IndentOptions::default()
                        },
                        None,
                    )
                    .unwrap();
                    if json!(actual) != *expected {
                        mismatches.push(format!(
                            "{name} / {} at {at} (configured={configured}, break={brk:?}, stack={}, left={}): expected {expected}, got {actual:?}",
                            probe["probe"], probe["stack"], probe["left"],
                        ));
                    }
                }
            }
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn enter_fallback_uses_json_indent_at_quote_gaps() {
    let mut mismatches = Vec::new();
    for case in cases() {
        let name = case["name"].as_str().unwrap();
        for probe in case["probes"].as_array().unwrap() {
            let at = byte(&probe["at"]);
            let state = state(&case, at, true);
            let mut editor = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
            let result = editor
                .key_event_with(
                    KeyEvent::new("Enter", Default::default()),
                    Duration::ZERO,
                    (),
                    Default::default(),
                )
                .unwrap();
            assert!(result.key.handled);
            let result = editor.view().state();
            let output = result.text().as_str();
            let head = result.selection().main().head();
            if (output, head) != (probe["output"].as_str().unwrap(), byte(&probe["head"])) {
                mismatches.push(format!(
                    "{name} / {} at {at}: expected {} @ {}, got {output:?} @ {head}",
                    probe["probe"], probe["output"], probe["head"],
                ));
            }
            assert_eq!(editor.view().undo_depth(), 1);
            editor.view_mut().undo().unwrap();
            let restored = editor.view().state();
            assert_eq!(restored.text().as_str(), case["source"].as_str().unwrap());
            assert_eq!(restored.selection().main().head(), at);
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}
