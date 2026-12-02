//! Replay pinned quote input in Markdown, using original UTF-8 byte offsets.

use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Change, ChangeSet, EditorSelection, EditorState, Extension,
    LINE_SEPARATOR, Text, Transaction,
    autocomplete::brackets::{close_bracket_syntax_provider, insert_bracket},
    language::markdown::{MarkdownCodeLanguages, MarkdownParserConfig, markdown_with_parser},
    language_data::NativeLanguage,
    setup::basic_setup,
    view::keymap::KeyPlatform,
};
use serde_json::{Value, json};

fn markdown() -> Extension {
    markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Resolve(Arc::new(
                |name| match name {
                    "python" | "py" => Some(NativeLanguage::Python),
                    "json" => Some(NativeLanguage::Json),
                    _ => None,
                },
            ))),
            ..Default::default()
        },
    )
}

fn heads(state: &EditorState) -> Vec<usize> {
    state
        .selection()
        .ranges()
        .iter()
        .map(|r| r.head())
        .collect()
}

#[test]
fn python_markdown_quote_input_matches_pinned_changes_and_carets() {
    let mut failures = Vec::new();
    for line in include_str!("fixtures/python_markdown_quote_input.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let separator = row["separator"].as_str();
        let text = if let Some(lines) = row["input"].as_array() {
            Text::from_lines(
                &lines
                    .iter()
                    .map(|line| line.as_str().unwrap())
                    .collect::<Vec<_>>(),
            )
        } else {
            let input = row["input"].as_str().unwrap();
            if separator == Some("\n") {
                // The CR before a stored LF is content, not half of a raw CRLF.
                Text::from_lines(&input.split('\n').collect::<Vec<_>>())
            } else {
                Text::new(input)
            }
        };
        let selection = EditorSelection::new(
            serde_json::from_value::<Vec<usize>>(row["heads"].clone())
                .unwrap()
                .into_iter()
                .map(|head| EditorSelection::cursor(head, None, None, None))
                .collect(),
            0,
        )
        .unwrap();
        let state = EditorState::create_from_text(
            text,
            Some(selection),
            Extension::group([
                markdown(),
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                separator.map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into())),
            ]),
        )
        .unwrap();
        let mut editor = basic_setup(state, KeyPlatform::Linux).unwrap();
        for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let key = step["key"].as_str().unwrap();
            let state = editor.view().state();
            let proposal = insert_bracket(state, key).unwrap();
            let handled = proposal.is_some();
            let tx = proposal.unwrap_or_else(|| {
                state
                    .replace_selection(key)
                    .unwrap()
                    .with_user_event("input.type")
            });
            let changes = tx
                .changes()
                .changes()
                .map(|(range, text)| (range.start, range.end, text))
                .collect::<Vec<_>>();
            let event = tx.user_event();
            let mut planned = state.clone();
            planned
                .update(tx.clone().with_preserved_replacements())
                .unwrap();
            assert!(editor.insert_text(key, Duration::ZERO, ()).unwrap());
            let next = editor.view().state();
            assert_eq!(next.text(), planned.text(), "{name}: setup text");
            assert_eq!(heads(next), heads(&planned), "{name}: setup carets");
            let actual = json!({"key": key, "handled": handled, "changes": changes, "event": event,
                "text": next.text().as_str(), "heads": heads(next)});
            if actual != *step {
                failures.push(format!(
                    "{name}, step {}: expected {step}, got {actual}",
                    i + 1
                ));
                break;
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn python_markdown_quote_input_reads_only_current_mounts_and_respects_provider_precedence() {
    let source = "> ```python\r\n> x = [\r\n> \"猫\"]\r\n> ```";
    let at = source.find('"').unwrap();
    let open = |extension| {
        EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(at, at)),
            Extension::group([markdown(), extension]),
        )
        .unwrap()
    };
    let mut state = open(Extension::default());
    let retained = state.clone();
    let start = source.find("python").unwrap();
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(start..start + "python".len(), "text")).unwrap(),
        ))
        .unwrap();
    assert!(insert_bracket(&state, "\"").unwrap().is_none());
    assert!(insert_bracket(&retained, "\"").unwrap().is_some());
    assert!(
        insert_bracket(&open(close_bracket_syntax_provider(|_, _| {})), "\"")
            .unwrap()
            .is_none()
    );
}
