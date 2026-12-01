use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Compartment, EditorSelection, EditorState, Extension, Text,
    Transaction,
    autocomplete::brackets::{close_bracket_syntax_provider, close_brackets, insert_bracket},
    language::markdown::{
        MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_with_parser,
    },
    language_data::{NativeLanguage, json_language},
    setup::basic_setup,
    view::keymap::KeyPlatform,
};
use serde_json::{Value, json};

fn markdown(configured: bool) -> Extension {
    let code_languages = if configured {
        MarkdownCodeLanguages::Configured {
            resolve: Arc::new(|name| {
                (name == "json").then(|| MarkdownCodeParser::Json(json_language().clone()))
            }),
            fallback: None,
        }
    } else {
        MarkdownCodeLanguages::Resolve(Arc::new(|name| {
            (name == "json").then_some(NativeLanguage::Json)
        }))
    };
    markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(code_languages),
            ..Default::default()
        },
    )
}

fn plan(state: &EditorState) -> (Value, Value) {
    let Some(tr) = insert_bracket(state, "\"").unwrap() else {
        return (Value::Null, Value::Null);
    };
    let mut next = state.clone();
    next.update(tr).unwrap();
    let heads: Vec<_> = next.selection().ranges().iter().map(|r| r.head()).collect();
    (json!(next.text().as_str()), json!(heads))
}

#[test]
fn json_quote_input_uses_the_mounted_tree_for_each_caret() {
    for line in include_str!("fixtures/markdown_json_quotes.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let heads: Vec<usize> = serde_json::from_value(row["heads"].clone()).unwrap();
        for configured in [false, true] {
            let selection = EditorSelection::new(
                heads
                    .iter()
                    .map(|&at| EditorSelection::cursor(at, None, None, None))
                    .collect(),
                0,
            )
            .unwrap();
            let state = EditorState::create_from_text(
                Text::new(source),
                Some(selection),
                Extension::group([
                    ALLOW_MULTIPLE_SELECTIONS.of(true),
                    close_brackets(),
                    markdown(configured),
                ]),
            )
            .unwrap();
            let ranges: Vec<_> = json_language()
                .find_regions(&state)
                .into_iter()
                .map(|r| [r.start, r.end])
                .collect();
            assert_eq!(json!(ranges), row["regions"], "{name}");
            let (next, heads) = plan(&state);
            assert_eq!(next, row["next"], "{name}");
            assert_eq!(heads, row["afterHeads"], "{name}");
        }
    }
}

#[test]
fn detached_markdown_mounts_do_not_supply_quote_syntax() {
    let source = "```json\r\n[\"x\"]\r\n```";
    let at = source.find('"').unwrap();
    let scope = Compartment::new();
    let mut state = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(at, at)),
        Extension::group([close_brackets(), scope.of(markdown(true))]),
    )
    .unwrap();
    let retained = state.clone();
    assert_eq!(plan(&state).1, json!([at + 1]));
    state
        .update(Transaction::default().with_effects([scope.reconfigure(Extension::default())]))
        .unwrap();
    assert!(plan(&state).0.is_null());
    assert_eq!(plan(&retained).1, json!([at + 1]));
}

#[test]
fn basic_setup_types_and_undoes_a_mounted_json_pair() {
    let source = "> ```json\r\n> [\"x\"]\r\n> ```";
    let at = source.find('"').unwrap();
    let state = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(at, at)),
        markdown(true),
    )
    .unwrap();
    let mut editor = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
    assert!(
        editor
            .insert_text("\"", Duration::from_millis(1), ())
            .unwrap()
    );
    let edited = editor.view().state();
    assert_eq!(
        edited.text().as_str(),
        format!("{}\"\"{}", &source[..at], &source[at..])
    );
    assert_eq!(edited.selection().main().head(), at + 1);
    assert_eq!(editor.view_mut().undo(), Some(()));
    assert_eq!(editor.view().state().text().as_str(), source);
    assert_eq!(editor.view().state().selection().main().head(), at);
}

#[test]
fn explicit_quote_provider_keeps_its_precedence() {
    let source = "```json\n[\"x\"]\n```";
    let at = source.find('"').unwrap();
    let state = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(at, at)),
        Extension::group([
            close_brackets(),
            markdown(true),
            close_bracket_syntax_provider(|_, _| {}),
        ]),
    )
    .unwrap();
    assert!(plan(&state).0.is_null());
}
