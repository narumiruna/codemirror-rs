use codemirror_rs::{
    EditorSelection, EditorState, Extension,
    autocomplete::brackets::{close_brackets, insert_bracket},
    language::yaml::frontmatter_language::YamlFrontmatterLanguage,
    language_data::{NativeLanguage, rust_language},
};
use serde_json::{Value, json};

#[test]
fn rust_quote_input_uses_body_syntax_in_original_bytes() {
    for wrapper in [
        YamlFrontmatterLanguage::new(NativeLanguage::Rust),
        YamlFrontmatterLanguage::with_rust(rust_language().clone()),
    ] {
        let extension = Extension::group([
            wrapper.state_field(Extension::default()).extension(),
            close_brackets(),
        ]);
        for line in include_str!("fixtures/yaml_frontmatter_rust_quotes.jsonl")
            .lines()
            .skip(1)
        {
            let row: Value = serde_json::from_str(line).unwrap();
            let name = row["name"].as_str().unwrap();
            let mut state =
                EditorState::with_extensions(row["source"].as_str().unwrap(), extension.clone())
                    .unwrap();
            let at: usize = serde_json::from_value(row["at"].clone()).unwrap();
            state
                .set_selection(EditorSelection::single(at, at))
                .unwrap();
            for expected in row["steps"].as_array().unwrap() {
                let plan = insert_bracket(&state, "\"").unwrap();
                let handled = plan.is_some();
                let tr = plan.unwrap_or_else(|| state.replace_selection_parsed("\"").unwrap());
                state.update(tr).unwrap();
                assert_eq!(
                    json!({"handled": handled, "raw": state.text().as_str(), "head": state.selection().main().head()}),
                    *expected,
                    "{name}"
                );
            }
        }
    }
}
