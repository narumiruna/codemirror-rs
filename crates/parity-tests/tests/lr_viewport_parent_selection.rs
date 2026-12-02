use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, SelectionRange, Text,
    language::{
        java::JavaTop,
        lezer::select_lr_parent_syntax,
        markdown::{MarkdownConfig, markdown},
    },
    language_data::{
        NativeLanguage, cpp_language, go_language, java_language, json_language, lezer_language,
        rust_language, xml_language, yaml_language,
    },
    setup::{SetupEditor, basic_setup},
    view::{
        LrViewportExt,
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        update_listener,
    },
};
use serde_json::{Value, json};

fn config(name: &str) -> (NativeLanguage, Extension) {
    use NativeLanguage::*;
    match name {
        "cpp" => (Cpp, cpp_language().viewport_extension()),
        "go" => (Go, go_language().viewport_extension()),
        "java" => (Java, java_language().viewport_extension()),
        "java-class" => (
            Java,
            java_language()
                .configure(Some(JavaTop::ClassContent), None, None)
                .viewport_extension(),
        ),
        "json" => (Json, json_language().viewport_extension().unwrap()),
        "lezer" => (LezerGrammar, lezer_language().viewport_extension().unwrap()),
        "rust" => (Rust, rust_language().viewport_extension()),
        "xml" => (Xml, xml_language().viewport_extension()),
        "yaml" => (Yaml, yaml_language().viewport_extension()),
        _ => panic!("unexpected language {name}"),
    }
}

fn synchronous_extension(name: &str) -> Extension {
    match name {
        "cpp" => cpp_language().extension(),
        "go" => go_language().extension(),
        "java" => java_language().extension(),
        "java-class" => java_language()
            .configure(Some(JavaTop::ClassContent), None, None)
            .extension(),
        "json" => json_language().extension(),
        "lezer" => lezer_language().extension(),
        "rust" => rust_language().extension(),
        "xml" => xml_language().extension(),
        "yaml" => yaml_language().extension(),
        _ => panic!("unexpected language {name}"),
    }
}

fn selection(row: &Value) -> EditorSelection {
    let ranges: Vec<(usize, usize, bool)> = serde_json::from_value(row["ranges"].clone()).unwrap();
    EditorSelection::new(
        ranges
            .into_iter()
            .map(|(anchor, head, undirectional)| {
                if undirectional {
                    EditorSelection::undirectional_range(anchor, head)
                } else {
                    SelectionRange::new(anchor, head)
                }
            })
            .collect(),
        usize::try_from(row["main"].as_u64().unwrap()).unwrap(),
    )
    .unwrap()
}

fn snapshot(selection: &EditorSelection) -> Value {
    json!({"main": selection.main_index(), "ranges": selection.ranges().iter().map(|range| (range.anchor(), range.head(), range.undirectional())).collect::<Vec<_>>()})
}

fn expand(editor: &mut SetupEditor<()>) -> bool {
    editor
        .key_event(
            KeyEvent::new(
                "i",
                KeyModifiers {
                    control: true,
                    ..Default::default()
                },
            ),
            Duration::ZERO,
            (),
        )
        .unwrap()
        .1
        .is_some()
}

#[test]
fn basic_setup_expands_selection_in_each_published_lr_grammar() {
    check_parent_selection(true);
}

#[test]
fn basic_setup_expands_selection_in_each_synchronous_lr_grammar() {
    check_parent_selection(false);
}

fn check_parent_selection(viewport: bool) {
    for line in include_str!("fixtures/lr_viewport_parent_selection.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let (language, extension) = if viewport {
            config(name)
        } else {
            (config(name).0, synchronous_extension(name))
        };
        for scenario in row["scenarios"].as_array().unwrap() {
            let reports = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&reports);
            let state = EditorState::create_from_text(
                Text::new(source),
                Some(selection(&scenario["selection"])),
                Extension::group([
                    extension.clone(),
                    ALLOW_MULTIPLE_SELECTIONS.of(true),
                    update_listener(move |update| {
                        for step in update.transactions {
                            let tr = &step.transaction;
                            assert!(tr.changes().is_empty());
                            log.lock()
                                .unwrap()
                                .push(json!([tr.user_event(), tr.scroll_into_view()]));
                        }
                        Ok(())
                    }),
                ]),
            )
            .unwrap();
            let mut editor = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
            if viewport {
                assert!(
                    editor
                        .view()
                        .lr_syntax_tree(language, source.len())
                        .unwrap()
                        .complete
                );
            }
            for step in scenario["steps"].as_array().unwrap() {
                assert_eq!(
                    json!(expand(&mut editor)),
                    step["handled"],
                    "{name}: {scenario}"
                );
                let observed = std::mem::take(&mut *reports.lock().unwrap());
                let expected = if step["handled"] == true {
                    vec![json!([step["event"], step["reveal"]])]
                } else {
                    Vec::new()
                };
                assert_eq!(observed, expected, "{name}: {scenario}");
                assert_eq!(
                    snapshot(editor.view().state().selection()),
                    step["selection"],
                    "{name}: {scenario}"
                );
                assert_eq!(editor.view().state().text().as_str(), source);
            }
        }
    }
}

#[test]
fn lr_parent_selection_preserves_syntax_precedence() {
    let source = "class A {}\n    class B {}";
    let markdown = markdown(MarkdownConfig::default());
    let make = |position, extension| {
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(position, position)),
            extension,
        )
        .unwrap();
        basic_setup::<()>(state, KeyPlatform::Linux).unwrap()
    };
    let whitespace = source.find('\n').unwrap() + 2;
    let mut fallback = make(whitespace, markdown.clone());
    assert!(expand(&mut fallback));
    let mut java = make(
        whitespace,
        Extension::group([java_language().viewport_extension(), markdown]),
    );
    assert!(
        java.view()
            .lr_syntax_tree(NativeLanguage::Java, source.len())
            .unwrap()
            .complete
    );
    assert!(!expand(&mut java));

    let state = make(
        source.find('A').unwrap(),
        java_language().viewport_extension(),
    );
    let state = state.view().state();
    let parser = NativeLanguage::Java;
    let stale = parser.parse(Text::new(source.replace('A', "C"))).unwrap();
    let current = parser.parse(Text::new(source)).unwrap();
    assert!(
        select_lr_parent_syntax(state, Some(&stale))
            .unwrap()
            .is_none()
    );
    assert!(
        select_lr_parent_syntax(state, Some(&current))
            .unwrap()
            .is_some()
    );
}

#[test]
fn parent_expansion_cannot_read_a_private_java_viewport_stage() {
    let source = format!(
        "{}class Tail {{ String value = \"😀 text\"; }}",
        "class Live {}\r\n".repeat(440)
    );
    let len = source.len();
    let (language, extension) = config("java");
    let at = source.find('😀').unwrap() + '😀'.len_utf8();
    let state = EditorState::create_from_text(
        Text::new(&source),
        Some(EditorSelection::single(at, at)),
        extension,
    )
    .unwrap();
    let mut editor = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
    let output = editor
        .view_mut()
        .ensure_lr_syntax_tree(language, len, 20_000)
        .unwrap()
        .unwrap();
    assert!(output.complete);
    assert!(editor.view().lr_syntax_tree(language, len).is_none());
    assert!(!expand(&mut editor));
    assert_eq!(editor.view().state().selection().main().range(), at..at);
    assert!(
        editor
            .view_mut()
            .force_lr_parsing(language, len, 0)
            .unwrap()
    );
    assert!(expand(&mut editor));
    let selected = editor.view().state().selection().main().range();
    assert_eq!(
        editor.view().state().text().slice(selected),
        Some("\"😀 text\"")
    );
}
