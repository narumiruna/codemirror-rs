use std::time::Duration;

use codemirror_rs::{
    EditorSelection, EditorState, Text,
    autocomplete::brackets::insert_bracket,
    language_data::{CatalogLanguageExt, LANGUAGES, LanguageDescription},
    setup::basic_setup,
    view::keymap::KeyPlatform,
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

#[test]
fn stock_python_attachment_supplies_quote_syntax_to_basic_setup() {
    let bundle = LanguageDescription::match_name(LANGUAGES, "Python", false)
        .unwrap()
        .catalog_support_load()
        .unwrap()
        .load()
        .now_or_never()
        .unwrap()
        .unwrap()
        .extension()
        .unwrap();
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/language_data_python_quotes.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let head = usize::try_from(row["head"].as_u64().unwrap()).unwrap();
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(head, head)),
            bundle.clone(),
        )
        .unwrap();
        let mut editor = basic_setup(state, KeyPlatform::Linux).unwrap();
        for (index, expected) in row["steps"].as_array().unwrap().iter().enumerate() {
            let key = expected["key"].as_str().unwrap();
            let paired = insert_bracket(editor.view().state(), key)
                .unwrap()
                .is_some();
            assert!(editor.insert_text(key, Duration::ZERO, ()).unwrap());
            let done = editor.view().state();
            let actual = json!({"key": key, "paired": paired, "text": done.text().as_str(),
                "head": done.selection().main().head()});
            if actual != *expected {
                mismatches.push(format!(
                    "{name}, step {}: expected {expected}; got {actual}",
                    index + 1
                ));
                break;
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
