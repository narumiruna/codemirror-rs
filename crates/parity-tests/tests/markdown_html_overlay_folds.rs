use codemirror_rs::{
    EditorState,
    language::{
        fold::foldable_in_state,
        markdown::{MarkdownConfig, MarkdownParserConfig, markdown, markdown_with_parser},
    },
    language_data::NativeLanguage,
};
use serde_json::{Value, json};

#[test]
fn pinned_installed_markdown_html_overlay_folds() {
    let mut rows = include_str!("fixtures/markdown_html_overlay_folds.jsonl").lines();
    let capture: Value = serde_json::from_str(rows.next().unwrap()).unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    for pin in capture["packages"].as_array().unwrap() {
        let expected = ["packages", "referenceDependencies"]
            .into_iter()
            .flat_map(|category| manifest[category].as_array().unwrap())
            .find(|expected| expected["name"] == pin["name"])
            .unwrap();
        for key in ["name", "version", "integrity", "commit"] {
            assert_eq!(pin[key], expected[key], "{}: {key}", pin["name"]);
        }
    }

    let mut differences = Vec::new();
    for row in rows {
        let row: Value = serde_json::from_str(row).unwrap();
        let source = row["source"].as_str().unwrap();
        let config = MarkdownConfig::default();
        let extension = if row["htmlFence"].as_bool().unwrap() {
            markdown_with_parser(
                config,
                MarkdownParserConfig {
                    default_code_language: Some(NativeLanguage::Html),
                    ..Default::default()
                },
            )
        } else {
            markdown(config)
        };
        let state = EditorState::with_extensions(source, extension).unwrap();
        let folds = row["folds"].as_array().unwrap();
        assert_eq!(state.text().line_count(), folds.len(), "{}", row["name"]);
        for (index, expected) in folds.iter().enumerate() {
            let line = state.text().line(index + 1).unwrap();
            let actual = foldable_in_state(&state, line.range.start, line.range.end)
                .map(|range| [range.start, range.end]);
            if json!(actual) != *expected {
                differences.push(format!(
                    "{} line {}: expected {expected}, got {}",
                    row["name"],
                    index + 1,
                    json!(actual)
                ));
            }
        }
    }
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));
}
