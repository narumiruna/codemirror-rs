use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, Text,
    language::{
        json::viewport_bracket_gap,
        lezer::CLOSED_BY,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_with_parser,
        },
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{JsonLanguage, json_language},
    setup::basic_setup,
    view::{
        EditorView, LrViewportExt,
        keymap::{KeyEvent, KeyPlatform},
    },
};
use serde_json::Value;

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn language(config: &str) -> JsonLanguage {
    let (open, closed) = match config {
        "empty" => ("[", vec![]),
        "property" => ("{", vec!["Property".into()]),
        "string" => ("[", vec!["String".into()]),
        "stock" => return json_language().clone(),
        _ => panic!("unknown row configuration"),
    };
    json_language().with_node_props(&[
        CLOSED_BY.add(move |node| (node.name() == open).then(|| closed.clone()))
    ])
}

fn context(language: JsonLanguage, context: &str, viewport: bool) -> Extension {
    match context {
        "root" if viewport => language.viewport_extension().unwrap(),
        "root" => language.extension(),
        "Markdown" | "quoted Markdown" => markdown_with_parser(
            Default::default(),
            MarkdownParserConfig {
                code_languages: Some(MarkdownCodeLanguages::Configured {
                    resolve: Arc::new(move |name| {
                        (name == "json").then(|| MarkdownCodeParser::Json(language.clone()))
                    }),
                    fallback: None,
                }),
                ..Default::default()
            },
        ),
        "front matter" => YamlFrontmatterLanguage::with_json(language)
            .state_field(Extension::default())
            .extension(),
        _ => panic!("unknown parser context"),
    }
}

#[test]
fn enter_uses_configured_json_bracket_roles_in_each_context() {
    for line in include_str!("fixtures/json_enter_bracket_roles.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["source"].as_str().unwrap();
        let expected = row["output"].as_str().unwrap();
        let name = row["name"].as_str().unwrap();
        let where_ = row["context"].as_str().unwrap();
        let lang = language(row["config"].as_str().unwrap());
        for viewport in [false, true]
            .into_iter()
            .filter(|&viewport| !viewport || where_ == "root")
        {
            let at = byte(&row["head"]);
            let state = EditorState::create_from_text(
                Text::new(source),
                Some(EditorSelection::single(at, at)),
                context(lang.clone(), where_, viewport),
            )
            .unwrap();
            let mut editor = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
            let result = editor
                .key_event_with(
                    KeyEvent::new("Enter", Default::default()),
                    Duration::ZERO,
                    (),
                    Default::default(),
                )
                .unwrap();
            assert!(result.key.handled, "{name}: {where_}");
            assert_eq!(
                editor.view().state().text().as_str(),
                expected,
                "{name}: {where_}, viewport={viewport}"
            );
            assert_eq!(
                editor.view().state().selection().main().head(),
                byte(&row["after"]),
                "{name}: {where_}"
            );
            assert_eq!(editor.view().undo_depth(), 1, "{name}: {where_}");
            editor.view_mut().undo().unwrap();
            assert_eq!(
                editor.view().state().text().as_str(),
                source,
                "{name}: {where_}"
            );
        }
    }
}

#[test]
fn an_overrun_token_cannot_supply_a_gap_until_its_end_is_published() {
    let source = format!("[   \"💡{}\"]", "x".repeat(4_000));
    let state =
        EditorState::with_extensions(&source, language("string").viewport_extension().unwrap())
            .unwrap();
    let mut view = EditorView::<()>::new(state);
    let initial = view.json_syntax_tree(0).unwrap();
    assert!(initial.tree.root().range().end > initial.parsed_to);
    assert_eq!(viewport_bracket_gap(view.state(), 2), None);
    let end = source.len();
    assert!(
        view.ensure_json_syntax_tree(end, 20_000)
            .unwrap()
            .unwrap()
            .complete
    );
    assert_eq!(viewport_bracket_gap(view.state(), 2), None);
    assert!(view.force_json_parsing(end, 0).unwrap());
    assert_eq!(viewport_bracket_gap(view.state(), 2), Some(1..4));
}
