use codemirror_rs::{
    Compartment, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language::yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    language_data::{JavaTop, NativeLanguage, NativeSyntax, java_language},
};
use serde_json::{Value, json};

fn inspect(doc: &YamlFrontmatterDocument) -> Value {
    let NativeSyntax::Java(java) = doc.body() else {
        panic!("not a Java body")
    };
    let base = doc.body_range().start;
    let mut pending = vec![(0, java.root())];
    let mut nodes = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        nodes.push(json!([
            depth,
            node.name(),
            base + range.start,
            base + range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(nodes)
}

#[test]
fn java_bodies_follow_the_wrappers_line_policy() {
    let rows: Vec<Value> = include_str!("fixtures/yaml_frontmatter_java_line_policy.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let (pairs, remainder) = rows.as_chunks::<2>();
    assert!(remainder.is_empty());
    for [default, explicit] in pairs {
        assert!(default["separator"].is_null());
        assert_eq!(explicit["separator"], "\n");
        let top = default["top"].as_str().unwrap();
        let strict = default["strict"].as_bool().unwrap();
        let source = default["source"].as_str().unwrap();
        let wrapper = if strict {
            let top = match top {
                "Program" => JavaTop::Program,
                "ClassContent" => JavaTop::ClassContent,
                _ => unreachable!(),
            };
            YamlFrontmatterLanguage::with_java(java_language().configure(
                Some(top),
                Some(true),
                None,
            ))
        } else {
            YamlFrontmatterLanguage::new(NativeLanguage::Java)
        };
        let field = wrapper.state_field(Extension::default());
        let slot = Compartment::new();
        let mut state = EditorState::create_from_text(
            Text::new(source),
            None,
            Extension::group([field.extension(), slot.of(Extension::default())]),
        )
        .unwrap();
        let snapshot = |state: &EditorState| state.context().field(&field).unwrap().unwrap();
        let old = snapshot(&state);
        assert_eq!(
            inspect(old.as_ref().as_ref().unwrap()),
            default["nodes"],
            "{top} strict={strict}, default"
        );
        state
            .update(
                Transaction::default()
                    .with_effects([slot.reconfigure(LINE_SEPARATOR.of("\n".to_owned()))]),
            )
            .unwrap();
        let snapshot = snapshot(&state);
        assert_eq!(
            inspect(snapshot.as_ref().as_ref().unwrap()),
            explicit["nodes"],
            "{top} strict={strict}, explicit LF"
        );
        assert_eq!(state.text().as_str(), source);
        assert_eq!(
            inspect(old.as_ref().as_ref().unwrap()),
            default["nodes"],
            "{top} strict={strict}, retained"
        );
    }
}
