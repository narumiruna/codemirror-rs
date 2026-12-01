use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    language::{
        java::{JavaTop, viewport_bracket_gap},
        lezer::CLOSED_BY,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_with_parser,
        },
    },
    language_data::{NativeLanguage, java_language},
    setup::basic_setup,
    view::{
        EditorView, LrViewportExt,
        keymap::{KeyEvent, KeyPlatform},
        update_listener,
    },
};
use serde_json::{Value, json};

#[test]
fn a_java_viewport_gap_requires_both_nodes_in_the_published_prefix() {
    let source = format!("class Demo {{   String s = \"😀{}\"; }}", "x".repeat(4_500));
    let start = source.find('{').unwrap() + 1;
    let end = source.find("String").unwrap();
    let at = start + 1;
    let language = java_language().with_node_props(&[
        CLOSED_BY.add(|row| row.is("{").then(|| vec!["FieldDeclaration".into()]))
    ]);
    let state = EditorState::with_extensions(&source, language.viewport_extension()).unwrap();
    let mut view = EditorView::<()>::new(state);
    let grammar = NativeLanguage::Java;
    let first = view.lr_syntax_tree(grammar, at).unwrap();
    assert!(!first.complete);
    assert!(first.tree.root().range().end > first.parsed_to);
    assert_eq!(viewport_bracket_gap(view.state(), at), None);
    assert!(
        view.ensure_lr_syntax_tree(grammar, source.len(), 20_000)
            .unwrap()
            .unwrap()
            .complete
    );
    assert_eq!(viewport_bracket_gap(view.state(), at), None);
    assert!(view.force_lr_parsing(grammar, source.len(), 0).unwrap());
    assert_eq!(viewport_bracket_gap(view.state(), at), Some(start..end));
}

#[test]
fn enter_uses_stock_and_configured_java_delimiters() {
    for line in include_str!("fixtures/java_enter_bracket_roles.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let case = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let top = match row["top"].as_str().unwrap() {
            "Program" => JavaTop::Program,
            "ClassContent" => JavaTop::ClassContent,
            top => panic!("unexpected top {top}"),
        };
        let language = java_language().configure(Some(top), None, None);
        let language = match row["config"].as_str().unwrap() {
            "stock" => language,
            name => {
                let closes = match name {
                    "empty" => vec![],
                    "field" => vec!["FieldDeclaration".into()],
                    "method" => vec!["MethodDeclaration".into()],
                    _ => panic!("unexpected config {name}"),
                };
                language.with_node_props(&[
                    CLOSED_BY.add(move |row| row.is("{").then(|| closes.clone()))
                ])
            }
        };
        let head = usize::try_from(row["head"].as_u64().unwrap()).unwrap();
        let markdown = row["context"] == "Markdown";
        for viewport in [false, true]
            .into_iter()
            .filter(|&viewport| !viewport || !markdown)
        {
            let reports = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&reports);
            let state = EditorState::create_from_text(
                Text::new(source), Some(EditorSelection::single(head, head)), Extension::group([
                    if markdown {
                        markdown_with_parser(Default::default(), MarkdownParserConfig {
                            code_languages: Some(MarkdownCodeLanguages::Configured {
                                resolve: Arc::new(|_| None),
                                fallback: Some(MarkdownCodeParser::Java(language.clone())),
                            }),
                            ..Default::default()
                        })
                    } else if viewport { language.viewport_extension() } else { language.extension() },
                    LINE_SEPARATOR.of(row["sep"].as_str().unwrap().into()),
                    update_listener(move |update| {
                        for step in update.transactions {
                            let tr = &step.transaction;
                            if !tr.changes().is_empty() {
                                log.lock().unwrap().push(json!({
                                    "changes": tr.changes().changes().map(|(range, insert)| json!([range.start, range.end, insert])).collect::<Vec<_>>(),
                                    "event": tr.user_event(), "reveal": tr.scroll_into_view(),
                                }));
                            }
                        }
                        Ok(())
                    }),
                ]),
            ).unwrap();
            let mut editor = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
            let (key, applied) = editor
                .key_event(
                    KeyEvent::new("Enter", Default::default()),
                    Duration::ZERO,
                    (),
                )
                .unwrap();
            assert!(
                key.handled && applied.is_some(),
                "{case} viewport={viewport}"
            );
            assert_eq!(
                editor.view().state().text().as_str(),
                row["output"],
                "{case} viewport={viewport}"
            );
            assert_eq!(
                json!(editor.view().state().selection().main().head()),
                row["after"],
                "{case} viewport={viewport}"
            );
            assert_eq!(
                *reports.lock().unwrap(),
                vec![
                    json!({"changes": row["changes"], "event": row["event"], "reveal": row["reveal"]})
                ],
                "{case} viewport={viewport}"
            );
            assert_eq!(editor.view().undo_depth(), 1);
            assert_eq!(editor.view_mut().undo(), Some(()));
            assert_eq!(editor.view().state().text().as_str(), source);
            assert_eq!(editor.view().state().selection().main().head(), head);
        }
    }
}
