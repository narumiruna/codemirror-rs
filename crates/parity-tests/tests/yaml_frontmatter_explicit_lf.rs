use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language::{lezer::SyntaxNode, yaml::frontmatter_language::YamlFrontmatterLanguage},
    language_data::NativeLanguage,
    setup::basic_setup,
    view::keymap::{KeyEvent, KeyModifiers, KeyPlatform},
};
use serde_json::{Value, json};

fn outer_nodes(node: SyntaxNode<'_>, depth: usize, out: &mut Vec<Value>) {
    let range = node.range();
    out.push(json!([depth, node.name(), range.start, range.end]));
    for child in node.children() {
        outer_nodes(child, depth + 1, out);
    }
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/yaml_frontmatter_explicit_lf.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn explicit_lf_wrapper_nodes_keep_original_cr() {
    let language = YamlFrontmatterLanguage::new(NativeLanguage::Json);
    let field = language.state_field(Extension::default());
    for row in rows() {
        let source = row["source"].as_str().unwrap();
        let state = EditorState::create_from_text(
            Text::new(source),
            None,
            Extension::group([LINE_SEPARATOR.of("\n".to_owned()), field.extension()]),
        )
        .unwrap();
        let snapshot = state.context().field(&field).unwrap().unwrap();
        let doc = snapshot.as_ref().as_ref().unwrap();
        let mut nodes = Vec::new();
        outer_nodes(doc.wrapper_tree().unwrap().root(), 0, &mut nodes);
        assert_eq!(json!(nodes), row["nodes"], "{}", row["name"]);
        assert_eq!(doc.text().as_str(), source);
    }
}

#[test]
fn explicit_lf_parent_selection_uses_mounts_but_never_splits_crlf() {
    let language = YamlFrontmatterLanguage::new(NativeLanguage::Json);
    let field = language.state_field(Extension::default());
    for row in rows() {
        let source = row["source"].as_str().unwrap();
        let at = usize::try_from(row["at"].as_u64().unwrap()).unwrap();
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(at, at)),
            Extension::group([LINE_SEPARATOR.of("\n".to_owned()), field.extension()]),
        )
        .unwrap();
        let mut editor = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
        let event = || {
            KeyEvent::new(
                "i",
                KeyModifiers {
                    control: true,
                    ..Default::default()
                },
            )
        };
        let splits = |at: usize| at > 0 && source.as_bytes().get(at - 1..=at) == Some(b"\r\n");
        let steps = row["steps"].as_array().unwrap();
        let mut diverged = false;
        let mut terminal = json!([at, at]);
        for (step, expected) in steps.iter().enumerate() {
            let before = editor.view().state().selection().main();
            editor
                .key_event_with(
                    event(),
                    Duration::from_millis(step as u64),
                    (),
                    Default::default(),
                )
                .unwrap();
            let view = editor.view();
            let main = view.state().selection().main();
            let done = main != before;
            let split = splits(main.anchor()) || splits(main.head());
            assert!(!split, "{} step {step}", row["name"]);
            if expected[3].as_bool().unwrap() {
                diverged = true;
            } else {
                terminal = json!([expected[0], expected[1]]);
            }
            if !diverged {
                assert_eq!(
                    json!([main.anchor(), main.head(), done, split]),
                    *expected,
                    "{} step {step}",
                    row["name"]
                );
            }
            assert_eq!(view.state().text().as_str(), source);
            assert_eq!(view.undo_depth(), 0);
        }
        let main = editor.view().state().selection().main();
        assert_eq!(
            json!([main.anchor(), main.head()]),
            terminal,
            "{}",
            row["name"]
        );
        editor
            .key_event_with(event(), Duration::from_millis(16), (), Default::default())
            .unwrap();
        assert_eq!(
            editor.view().state().selection().main(),
            main,
            "{}",
            row["name"]
        );
    }
}

#[test]
fn reconfiguring_lf_rebuilds_only_the_changed_wrapper_snapshot() {
    let language = YamlFrontmatterLanguage::new(NativeLanguage::Json);
    let field = language.state_field(Extension::default());
    let separator = Compartment::new();
    let text = "---\r\nname: cat\r\n---\r\n{\"x\": 12}";
    let mut state = EditorState::create_from_text(
        Text::new(text),
        None,
        Extension::group([separator.of(Extension::default()), field.extension()]),
    )
    .unwrap();
    let snapshot = |state: &EditorState| state.context().field(&field).unwrap().unwrap();
    let old = snapshot(&state);
    state
        .update(
            Transaction::default()
                .with_effects([separator.reconfigure(LINE_SEPARATOR.of("\n".to_owned()))]),
        )
        .unwrap();
    let current = snapshot(&state);
    assert!(!Arc::ptr_eq(&old, &current));
    let syntax_start = |snap: &Option<
        codemirror_rs::language::yaml::frontmatter_language::YamlFrontmatterDocument,
    >| {
        snap.as_ref()
            .unwrap()
            .wrapper_tree()
            .unwrap()
            .root()
            .children()
            .last()
            .unwrap()
            .range()
            .start
    };
    let body = text.find('{').unwrap();
    assert_eq!(syntax_start(&old), body);
    assert_eq!(syntax_start(&current), body - 1);
    for snap in [&old, &current] {
        let doc = snap.as_ref().as_ref().unwrap();
        assert_eq!(doc.body_range(), body..text.len());
        assert_eq!(doc.text().as_str(), text);
    }
    state
        .update(Transaction::default().with_selection(EditorSelection::single(body + 1, body + 1)))
        .unwrap();
    assert!(Arc::ptr_eq(&current, &snapshot(&state)));
}
