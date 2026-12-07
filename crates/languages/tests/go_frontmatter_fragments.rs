use codemirror_languages::{
    language::{
        lezer::{ParseError, SyntaxTree},
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
        },
    },
    language_data::go_language,
};
use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{ChangeSpec, EditorSelection, EditorState, TextInput},
};
use serde_json::{Value, json};
use std::sync::Arc;

#[test]
fn go_frontmatter_maps_physical_objects_and_reports_strict_errors_in_host_units() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/go_byte_declarations.jsonl")).unwrap();
    let source = format!(
        "{}package p\n{}",
        pin["header"].as_str().unwrap(),
        pin["line"]
            .as_str()
            .unwrap()
            .repeat(pin["count"].as_u64().unwrap() as usize)
    );
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&source.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        YamlUnitFrontmatterLanguage::with_go(go_language().configure(Some(true), None)).extension(),
    )
    .unwrap();
    let mut previous: Option<Arc<SyntaxTree>> = None;
    for step in pin["frontmatter"].as_array().unwrap() {
        if !step["change"].is_null() {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(step["change"].clone()).unwrap();
            state = state
                .update_specs(
                    &[ChangeSpec {
                        range: from..to,
                        insert: TextInput::Units(&insert.encode_utf16().collect::<Vec<_>>()),
                    }],
                    None,
                )
                .unwrap()
                .state;
        }
        let wrapper = yaml_frontmatter_syntax_utf16(&state).unwrap().unwrap();
        let tree = wrapper.body.as_ref().unwrap().tree.clone();
        let objects: Vec<_> = tree.raw().wast_objects().collect();
        let mut hash = 2166136261u32;
        for o in &objects {
            let r = o.range();
            for value in [
                o.depth() as u32,
                o.term().map_or(u32::MAX, u32::from),
                r.start as u32,
                r.end as u32,
                o.lookahead() as u32,
            ]
            .into_iter()
            .chain(o.words().iter().flatten().map(|&w| u32::from(w)))
            {
                hash = (hash ^ value).wrapping_mul(16777619);
            }
        }
        assert_eq!(json!([objects.len(), hash]), step["physical"]);
        if let Some(old) = &previous {
            let pairs: Vec<_> = objects
                .iter()
                .enumerate()
                .filter_map(|(i, o)| {
                    old.raw()
                        .wast_objects()
                        .position(|p| p.same_object(o))
                        .map(|j| [i, j])
                })
                .collect();
            assert_eq!(json!(pairs), step["pairs"]);
        }
        previous = Some(tree);
    }
    let at = pin["errorAt"].as_u64().unwrap() as usize;
    let invalid = ChangeSpec {
        range: at..at,
        insert: TextInput::Units(&[64]),
    };
    assert!(matches!(state.update_specs(&[invalid], None),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken {offset, ..}))) if offset == at));
}
