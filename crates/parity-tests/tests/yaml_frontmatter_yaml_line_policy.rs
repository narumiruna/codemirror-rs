use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language::yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    language_data::{NativeLanguage, NativeSyntax, yaml_language},
};
use serde_json::{Value, json};

fn nodes(doc: &YamlFrontmatterDocument) -> Value {
    let NativeSyntax::Yaml(yaml) = doc.body() else {
        panic!("expected a YAML body")
    };
    let offset = doc.body_range().start;
    let mut stack = vec![(0, yaml.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = stack.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.kind().name(),
            offset + range.start,
            offset + range.end
        ]));
        stack.extend(node.children().iter().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

#[test]
fn yaml_bodies_follow_the_wrappers_line_policy_through_edits() {
    let rows: Vec<Value> = include_str!("fixtures/yaml_frontmatter_yaml_line_policy.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let (pairs, remainder) = rows.as_chunks::<2>();
    assert!(remainder.is_empty());
    for wrapper in [
        YamlFrontmatterLanguage::new(NativeLanguage::Yaml),
        YamlFrontmatterLanguage::with_yaml(yaml_language().configure(Some(true), None)),
    ] {
        let field = wrapper.state_field(Extension::default());
        for [default, explicit] in pairs {
            assert!(default["separator"].is_null());
            assert_eq!(explicit["separator"], "\n");
            let name = default["name"].as_str().unwrap();
            let slot = Compartment::new();
            let mut state = EditorState::create_from_text(
                Text::new(default["source"].as_str().unwrap()),
                None,
                Extension::group([field.extension(), slot.of(Extension::default())]),
            )
            .unwrap();
            let snapshot = |state: &EditorState| state.context().field(&field).unwrap().unwrap();
            let retained = snapshot(&state);
            let view = |state: &EditorState| nodes(snapshot(state).as_ref().as_ref().unwrap());
            assert_eq!(view(&state), default["records"][0], "{name}: default");
            state
                .update(
                    Transaction::default()
                        .with_effects([slot.reconfigure(LINE_SEPARATOR.of("\n".to_owned()))]),
                )
                .unwrap();
            assert_eq!(view(&state), explicit["records"][0], "{name}: explicit LF");
            let edit = &explicit["edit"];
            let byte = |column: usize| usize::try_from(edit[column].as_u64().unwrap()).unwrap();
            let changes =
                ChangeSet::single(Change::new(byte(0)..byte(1), edit[2].as_str().unwrap()))
                    .unwrap();
            state.update(Transaction::new(changes)).unwrap();
            assert_eq!(state.text().as_str(), explicit["result"].as_str().unwrap());
            assert_eq!(
                view(&state),
                explicit["records"][1],
                "{name}: edited explicit LF"
            );
            state
                .update(
                    Transaction::default().with_effects([slot.reconfigure(Extension::default())]),
                )
                .unwrap();
            assert_eq!(
                view(&state),
                default["records"][1],
                "{name}: edited default"
            );
            assert_eq!(
                nodes(retained.as_ref().as_ref().unwrap()),
                default["records"][0],
                "{name}: retained"
            );
        }
    }
}
