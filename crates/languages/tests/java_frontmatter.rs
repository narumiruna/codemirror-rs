use codemirror_languages::{
    language::{
        java::JavaTop,
        lezer::ParseError,
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatterLanguage as Wrapper, yaml_frontmatter_syntax_utf16,
        },
    },
    language_data::java_language,
};
use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{ChangeSpec, EditorSelection, EditorState, TextInput},
};
use serde_json::{Value, json};
#[test]
fn configured_java_body_keeps_the_pin_donors_and_rejects_invalid_edits() {
    for row in include_str!("fixtures/java_frontmatter.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let (top, line) = if row["top"] == "Program" {
            (JavaTop::Program, "class A { T<U> f; }\n")
        } else {
            (JavaTop::ClassContent, "T<U> method() { return x; }\n")
        };
        let ext =
            Wrapper::with_java(java_language().configure(Some(top), Some(true), None)).extension();
        let doc = format!("---\nk: 123\n---\n{}", line.repeat(255))
            .encode_utf16()
            .collect::<Vec<_>>();
        let mut state = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap();
        let mut previous = None;
        for step in row["stages"].as_array().unwrap() {
            if let Some(edit) = step["edit"].as_array() {
                let insert = edit[2].as_str().unwrap().encode_utf16().collect::<Vec<_>>();
                state = state
                    .update_specs(
                        &[ChangeSpec {
                            range: edit[0].as_u64().unwrap() as usize
                                ..edit[1].as_u64().unwrap() as usize,
                            insert: TextInput::Units(&insert),
                        }],
                        None,
                    )
                    .unwrap()
                    .state;
            }
            let out = yaml_frontmatter_syntax_utf16(&state).unwrap().unwrap();
            let body = out.body.as_ref().unwrap();
            assert_eq!(json!(body.range.start), step["start"]);
            assert_eq!(json!(body.range.end), step["end"]);
            let mut shared = vec![];
            let mut hash = 2166136261u32;
            let old: Vec<_> = previous
                .iter()
                .flat_map(
                    |p: &std::sync::Arc<codemirror_languages::language::lezer::SyntaxTree>| {
                        p.raw().wast_objects()
                    },
                )
                .collect();
            for (i, obj) in body.tree.raw().wast_objects().enumerate() {
                for w in [
                    obj.term().map_or(u32::MAX, u32::from),
                    obj.range().start as u32,
                    obj.range().len() as u32,
                ] {
                    hash = (hash ^ w).wrapping_mul(16777619);
                }
                for w in obj.words().iter().flatten() {
                    hash = (hash ^ u32::from(*w)).wrapping_mul(16777619);
                }
                if let Some(j) = old.iter().position(|p| obj.same_object(p)) {
                    shared.push([i, j]);
                }
            }
            assert_eq!(json!(hash), step["hash"]);
            assert_eq!(json!(shared), step["shared"]);
            previous = Some(body.tree.clone());
        }
        let pos = row["pos"].as_u64().unwrap() as usize;
        assert!(
            matches!(state.update_specs(&[ChangeSpec{range:pos..pos,insert:TextInput::Units(&[33])}],None),Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken{offset,..})))if json!(offset)==row["error"])
        );
    }
}
