//! Compare Python Markdown indentation with the pinned CodeMirror packages.

use std::{num::NonZeroUsize, sync::Arc, time::Duration};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, TAB_SIZE, Text,
    language::{
        INDENT_UNIT, IndentDecision, IndentOptions, IndentStyle, get_indentation, indent_service,
        markdown::{MarkdownCodeLanguages, MarkdownParserConfig, markdown_with_parser},
    },
    language_data::NativeLanguage,
    setup::{SetupEditor, minimal_setup},
    view::keymap::{KeyEvent, KeyModifiers, KeyPlatform},
};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/python_markdown_indentation.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn open(row: &Value, extra: Extension) -> EditorState {
    let text = if let Some(lines) = row["input"].as_array() {
        Text::from_lines(
            &lines
                .iter()
                .map(|line| line.as_str().unwrap())
                .collect::<Vec<_>>(),
        )
    } else {
        Text::new(row["input"].as_str().unwrap())
    };
    let separator = row["separator"]
        .as_str()
        .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into()));
    let parser = if row["fallback"] == true {
        MarkdownParserConfig {
            default_code_language: Some(NativeLanguage::Python),
            ..Default::default()
        }
    } else {
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Resolve(Arc::new(|name| {
                (name == "python").then_some(NativeLanguage::Python)
            }))),
            ..Default::default()
        }
    };
    EditorState::create_from_text(
        text,
        None,
        Extension::group([
            markdown_with_parser(Default::default(), parser),
            separator,
            INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
            TAB_SIZE.of(NonZeroUsize::new(4).unwrap()),
            extra,
        ]),
    )
    .unwrap()
}

#[test]
fn python_markdown_indentation_matches_pinned_host_columns() {
    let mut failures = Vec::new();
    for row in fixture() {
        let state = open(&row, Extension::default());
        let override_indent =
            |start| (Some(start as u64) == row["reference"].as_u64()).then_some(8);
        for query in row["queries"].as_array().unwrap() {
            let at = query[0].as_u64().unwrap() as usize;
            for (i, options) in [
                IndentOptions::default(),
                IndentOptions {
                    simulate_break: Some(at),
                    ..Default::default()
                },
                IndentOptions {
                    simulate_break: Some(at),
                    simulate_double_break: true,
                    ..Default::default()
                },
                IndentOptions {
                    override_indentation: Some(&override_indent),
                    ..Default::default()
                },
            ]
            .into_iter()
            .enumerate()
            {
                let actual = get_indentation(&state, at, options, None).unwrap();
                if json!(actual) != query[i + 1] {
                    failures.push(format!(
                        "{}: byte {at} {:?}, options {i}: expected {}, got {actual:?}",
                        row["name"],
                        state.text().line_at(at).unwrap().text,
                        query[i + 1],
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn python_markdown_enter_uses_installed_indentation() {
    for row in fixture().filter(|row| !row["enter"].is_null()) {
        let enter = &row["enter"];
        let at = enter["at"].as_u64().unwrap() as usize;
        let mut state = open(&row, Extension::default());
        let before = state.text().clone();
        state
            .set_selection(EditorSelection::single(at, at))
            .unwrap();
        let mut editor: SetupEditor<()> = minimal_setup(state, KeyPlatform::Linux);
        let (key, _) = editor
            .key_event(
                KeyEvent::new("Enter", KeyModifiers::default()),
                Duration::ZERO,
                (),
            )
            .unwrap();
        assert!(key.handled, "{}", row["name"]);
        let state = editor.view().state();
        assert_eq!(state.text().as_str(), enter["result"].as_str().unwrap());
        assert_eq!(
            state.selection().main().head() as u64,
            enter["head"].as_u64().unwrap()
        );
        assert_eq!(
            editor.view().undo_depth() as u64,
            enter["depth"].as_u64().unwrap()
        );
        assert!(editor.view_mut().undo().is_some());
        let state = editor.view().state();
        assert_eq!(state.text(), &before);
        assert_eq!(state.selection(), &EditorSelection::single(at, at));
    }
}

#[test]
fn regular_services_can_override_or_suppress_python_indent() {
    let row = fixture()
        .find(|row| row["name"] == "Enter at an unfinished suite endpoint")
        .unwrap();
    let at = row["enter"]["at"].as_u64().unwrap() as usize;
    for (decision, expected) in [
        (IndentDecision::Column(8), Some(8)),
        (IndentDecision::Inherit, None),
    ] {
        let state = open(&row, indent_service(move |_, _| decision));
        assert_eq!(
            get_indentation(&state, at, Default::default(), None).unwrap(),
            expected
        );
    }
}
