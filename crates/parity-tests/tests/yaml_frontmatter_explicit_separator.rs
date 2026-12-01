use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        IndentOptions, fold::foldable_in_state, get_indentation,
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{NativeLanguage, yaml_language},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn verify(state: &EditorState, snapshot: &Value, name: &str) {
    for probe in snapshot["folds"].as_array().unwrap() {
        let (start, end) = (byte(&probe[0]), byte(&probe[1]));
        let fold = foldable_in_state(state, start, end).map(|range| [range.start, range.end]);
        assert_eq!(json!(fold), probe[2], "{name}: fold on {start}..{end}");
    }
    for probe in snapshot["indent"].as_array().unwrap() {
        let at = byte(&probe[0]);
        for (expected, options) in [
            (&probe[1], IndentOptions::default()),
            (
                &probe[2],
                IndentOptions {
                    simulate_break: Some(at),
                    simulate_double_break: true,
                    ..Default::default()
                },
            ),
        ] {
            let indentation = get_indentation(state, at, options, None).unwrap();
            assert_eq!(json!(indentation), *expected, "{name}: indent at {at}");
        }
    }
}

#[test]
fn header_services_use_current_editor_lines_and_do_not_change_retained_states() {
    check_header_services(YamlFrontmatterLanguage::new(NativeLanguage::Json));
    check_header_services(YamlFrontmatterLanguage::with_yaml(yaml_language().clone()));
}

fn check_header_services(language: YamlFrontmatterLanguage) {
    let wrapper = language.state_field(Extension::default());
    for case in include_str!("fixtures/yaml_frontmatter_explicit_separator.jsonl").lines() {
        let case: Value = serde_json::from_str(case).unwrap();
        let name = case["name"].as_str().unwrap();
        let source = case["source"].as_str().unwrap();
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([wrapper.extension(), slot.of(Extension::default())]),
        )
        .unwrap();
        verify(&state, &case["default"], name);
        let retained_default = state.clone();
        state
            .update(
                Transaction::default()
                    .with_effects([slot.reconfigure(LINE_SEPARATOR.of("::".to_owned()))]),
            )
            .unwrap();
        assert_eq!(state.text().as_str(), source, "{name}");
        verify(&state, &case["explicit"], name);
        let retained_explicit = state.clone();
        let edit = &case["edit"];
        let changes = ChangeSet::single(Change::new(
            byte(&edit[0])..byte(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        state.update(Transaction::new(changes)).unwrap();
        assert_eq!(state.text().as_str(), case["edited"].as_str().unwrap());
        verify(&state, &case["editedExplicit"], name);
        state
            .update(Transaction::default().with_effects([slot.reconfigure(Extension::default())]))
            .unwrap();
        verify(&state, &case["editedDefault"], name);
        verify(&retained_default, &case["default"], name);
        verify(&retained_explicit, &case["explicit"], name);
    }
}
