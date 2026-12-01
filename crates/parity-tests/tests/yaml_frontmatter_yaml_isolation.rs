use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, RangeValue, Text, Transaction,
    language::{
        BidiIsolateOptions,
        lezer::{ISOLATE, Isolation},
        yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    },
    language_data::{NativeLanguage, yaml_language},
    view::{Viewport, bidi::Direction},
};
use serde_json::{Value, json};

fn check(doc: &YamlFrontmatterDocument, step: &Value, options: BidiIsolateOptions, name: &str) {
    assert_eq!(doc.text().as_str(), step["source"]);
    let visible: Vec<[usize; 2]> = serde_json::from_value(step["visible"].clone()).unwrap();
    let viewport = Viewport::around(doc.text(), visible.into_iter().map(|[a, b]| a..b)).unwrap();
    let marks: Vec<_> = doc
        .bidi_isolate_marks(&viewport, options)
        .unwrap()
        .iter(0)
        .map(|mark| {
            assert_eq!(mark.value.class(), "cm-iso");
            assert!(mark.value.start_side() < 0 && mark.value.end_side() > 0);
            let direction = match mark.value.bidi_direction() {
                None => "auto",
                Some(Direction::Ltr) => "ltr",
                Some(Direction::Rtl) => "rtl",
            };
            json!([mark.from, mark.to, direction])
        })
        .collect();
    assert_eq!(json!(marks), step["marks"], "{name}: {}", step["source"]);
}

#[test]
fn yaml_frontmatter_collects_bidi_isolates_from_both_yaml_mounts() {
    for line in include_str!("fixtures/yaml_frontmatter_yaml_isolation.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let wrapper = if case["configured"] == true {
            YamlFrontmatterLanguage::with_yaml(yaml_language().with_node_props(&[ISOLATE.add(
                |node| match node.name() {
                    "FlowSequence" => Some(Some(Isolation::Ltr)),
                    "QuotedLiteral" => Some(Some(Isolation::Rtl)),
                    "Comment" => Some(None),
                    _ => None,
                },
            )]))
        } else {
            YamlFrontmatterLanguage::new(NativeLanguage::Yaml)
        };
        let options = BidiIsolateOptions {
            always_isolate: case["always"].as_bool().unwrap(),
            ..BidiIsolateOptions::default()
        };
        let steps = case["steps"].as_array().unwrap();
        let source = steps[0]["source"].as_str().unwrap();
        let mut direct = wrapper.parse(Text::new(source)).unwrap();
        let field = wrapper.state_field(Extension::default());
        let mut state = EditorState::with_extensions(source, field.extension()).unwrap();
        let snapshot = |state: &EditorState| state.context().field(&field).unwrap().unwrap();
        let retained = snapshot(&state);
        for step in steps {
            if let Some(change) = step.get("change") {
                let (from, to, insert): (usize, usize, String) =
                    serde_json::from_value(change.clone()).unwrap();
                let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
                direct.apply_changes(&changes).unwrap();
                state.update(Transaction::new(changes)).unwrap();
            }
            check(&direct, step, options, name);
            check(
                snapshot(&state).as_ref().as_ref().unwrap(),
                step,
                options,
                name,
            );
        }
        check(
            retained.as_ref().as_ref().unwrap(),
            &steps[0],
            options,
            name,
        );
    }
}
