use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    language::{
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::lezer_language,
};
use serde_json::{Value, json};

#[test]
fn lezer_frontmatter_body_uses_mounted_bracket_roles_and_types() {
    let mut mismatches = Vec::new();
    for json in include_str!("fixtures/lezer_yaml_bracket_syntax.jsonl").lines() {
        let row: Value = serde_json::from_str(json).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let host = YamlFrontmatterLanguage::with_lezer(lezer_language().clone())
            .state_field(Extension::default())
            .extension();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([
                host,
                row["separator"]
                    .as_str()
                    .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into())),
                bracket_matching(BracketMatchingOptions {
                    after_cursor: Some(true),
                    ..Default::default()
                }),
            ]),
        )
        .unwrap();
        for probe in row["probes"].as_array().unwrap() {
            let pos = probe["pos"].as_u64().unwrap() as usize;
            state
                .set_selection(EditorSelection::single(pos, pos))
                .unwrap();
            let hits = state_bracket_matches(&state).unwrap();
            assert!(hits.len() <= 1);
            let actual = hits.first().map(|hit| {
                json!([
                    [hit.start.start, hit.start.end],
                    hit.end.as_ref().map(|end| [end.start, end.end]),
                    hit.matched,
                ])
            });
            if json!(actual) != probe["hit"] {
                mismatches.push(format!(
                    "{name} at {pos} ({}): {actual:?} != {}",
                    probe["node"], probe["hit"]
                ));
            }
        }
        assert_eq!(state.text().as_str(), source);
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
