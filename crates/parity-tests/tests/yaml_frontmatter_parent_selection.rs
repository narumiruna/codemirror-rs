use std::time::Duration;

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Change, ChangeSet, ConfigurationError, EditError, EditorSelection,
    EditorState, Extension, Text, Transaction,
    language::{
        java::JavaTop,
        javascript::JavascriptOptions,
        yaml::frontmatter_language::{
            YamlFrontmatterLanguage, select_yaml_frontmatter_parent_syntax,
        },
    },
    language_data::{NativeLanguage, java_language, json_extension},
    legacy_modes::LegacyMode,
    setup::basic_setup,
    view::keymap::{KeyEvent, KeyModifiers, KeyPlatform},
};
use serde_json::{Value, json};

fn wrapper(name: &str) -> YamlFrontmatterLanguage {
    YamlFrontmatterLanguage::new(match name {
        "json" => NativeLanguage::Json,
        "yaml" => NativeLanguage::Yaml,
        "wast" => NativeLanguage::Wast,
        "rust" => NativeLanguage::Rust,
        "lezer" => NativeLanguage::LezerGrammar,
        "shell" => NativeLanguage::Legacy(LegacyMode::Shell),
        "html" => NativeLanguage::Html,
        "tsx" => NativeLanguage::Javascript(JavascriptOptions {
            jsx: true,
            typescript: true,
        }),
        "members" => {
            return YamlFrontmatterLanguage::with_java(java_language().configure(
                Some(JavaTop::ClassContent),
                Some(true),
                None,
            ));
        }
        _ => panic!("unexpected wrapper body: {name}"),
    })
}

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn key() -> KeyEvent<'static> {
    KeyEvent::new(
        "i",
        KeyModifiers {
            control: true,
            ..Default::default()
        },
    )
}

fn parent(state: &EditorState) -> Option<std::ops::Range<usize>> {
    let transaction = select_yaml_frontmatter_parent_syntax(state, None).unwrap()?;
    Some(transaction.selection().unwrap().main().range())
}

fn snapshot(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|r| json!([r.anchor(), r.head(), r.undirectional()]))
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

#[test]
fn header_edits_move_body_selection_without_rewriting_retained_or_rejected_snapshots() {
    let source = "---\r\nname: old\r\n---\r\nint x = 12;";
    let token = source.find("12").unwrap();
    let mut state = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(token + 1, token + 1)),
        wrapper("members")
            .state_field(Extension::default())
            .extension(),
    )
    .unwrap();
    let retained = state.clone();
    let from = source.find("old").unwrap();
    let replacement = "猫💡";
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(from..from + 3, replacement)).unwrap(),
        ))
        .unwrap();
    let shifted = token + replacement.len() - 3;
    assert_eq!(parent(&state), Some(shifted..shifted + 2));
    assert_eq!(parent(&retained), Some(token..token + 2));
    assert_eq!(retained.text().as_str(), source);
    assert_eq!(state.text().as_str(), source.replace("old", replacement));
    let rejected =
        Transaction::new(ChangeSet::single(Change::new(shifted..shifted + 2, "]")).unwrap());
    assert!(matches!(
        state.update(rejected),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            _
        )))
    ));
    assert_eq!(parent(&state), Some(shifted..shifted + 2));
    assert_eq!(state.text().as_str(), source.replace("old", replacement));
}

#[test]
fn frontmatter_selection_respects_whole_document_syntax_and_crlf_boundaries() {
    let source = "---\r\nname: value\r\n---\r\n{\"x\": 12}";
    let wrapper = wrapper("json")
        .state_field(Extension::default())
        .extension();
    let at = source.find("12").unwrap() + 1;
    let state = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(at, at)),
        wrapper.clone(),
    )
    .unwrap();
    assert_eq!(parent(&state), Some(at - 1..at + 1));
    let explicit = NativeLanguage::Json
        .support()
        .parse(Text::new(source))
        .unwrap();
    assert!(
        select_yaml_frontmatter_parent_syntax(&state, Some(explicit.syntax()))
            .unwrap()
            .is_none()
    );
    let attached = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(at, at)),
        Extension::group([wrapper.clone(), json_extension()]),
    )
    .unwrap();
    assert_eq!(parent(&attached), None);
    let split = source.find('\r').unwrap() + 1;
    let invalid = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(split, split)),
        wrapper,
    )
    .unwrap();
    assert_eq!(parent(&invalid), None);
}

#[test]
fn mod_i_uses_the_yaml_wrapper_header_and_body_syntax() {
    for line in include_str!("fixtures/yaml_frontmatter_parent_selection.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let field = wrapper(row["language"].as_str().unwrap()).state_field(Extension::default());
        let ranges = row["start"]["ranges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| EditorSelection::single(byte(&row[0]), byte(&row[1])).main())
            .collect();
        let selection = EditorSelection::new(ranges, byte(&row["start"]["main"])).unwrap();
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(selection),
            Extension::group([field.extension(), ALLOW_MULTIPLE_SELECTIONS.of(true)]),
        )
        .unwrap();
        let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
        assert_eq!(
            snapshot(setup.view().state().selection()),
            row["start"],
            "{name}"
        );
        for (step, expected) in row["steps"].as_array().unwrap().iter().enumerate() {
            let before = setup.view().state().selection().clone();
            setup
                .key_event_with(
                    key(),
                    Duration::from_millis(step as u64),
                    (),
                    Default::default(),
                )
                .unwrap();
            let view = setup.view();
            let mut actual = snapshot(view.state().selection());
            actual["done"] = (&before != view.state().selection()).into();
            assert_eq!(&actual, expected, "{name} step {step}");
            assert_eq!(view.state().text().as_str(), source);
            assert_eq!(view.undo_depth(), 0);
        }
    }
}
