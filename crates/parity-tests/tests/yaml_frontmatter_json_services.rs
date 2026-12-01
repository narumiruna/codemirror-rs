use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    StateField, Transaction,
    autocomplete::brackets::{close_brackets, insert_bracket},
    language::{
        IndentOptions,
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        get_indentation,
        yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    },
    language_data::{NativeLanguage, json_language},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn verify(
    state: &mut EditorState,
    field: &StateField<Option<YamlFrontmatterDocument>>,
    snapshot: &Value,
    name: &str,
) {
    assert_eq!(json!(state.text().as_str()), snapshot["raw"], "{name}");
    let doc = state.context().field(field).unwrap().unwrap();
    assert_eq!(
        json!(doc.as_ref().as_ref().unwrap().body_range().start),
        snapshot["bodyStart"],
        "{name}"
    );
    for probe in snapshot["indent"].as_array().unwrap() {
        let at = byte(&probe[0]);
        let result = get_indentation(state, at, IndentOptions::default(), None).unwrap();
        assert_eq!(json!(result), probe[1], "{name}: indent at {at}");
    }
    for probe in snapshot["brackets"].as_array().unwrap() {
        let at = byte(&probe[0]);
        state
            .set_selection(EditorSelection::single(at, at))
            .unwrap();
        let results = state_bracket_matches(state).unwrap();
        assert!(results.len() <= 1);
        let result = results.first().map(|m| {
            json!([
                [m.start.start, m.start.end],
                m.end.as_ref().map(|r| [r.start, r.end]),
                m.matched
            ])
        });
        assert_eq!(json!(result), probe[1], "{name}: match near {at}");
    }
    for probe in snapshot["quotes"].as_array().unwrap() {
        let at = byte(&probe[0]);
        state
            .set_selection(EditorSelection::single(at, at))
            .unwrap();
        let result = insert_bracket(state, "\"").unwrap().map(|transaction| {
            let changes: Vec<_> = transaction
                .changes()
                .changes()
                .map(|(r, text)| json!([r.start, r.end, text]))
                .collect();
            let head = transaction.selection().map_or(at, |s| s.main().head());
            json!([changes, head - at])
        });
        assert_eq!(json!(result), probe[1], "{name}: quote at {at}");
    }
}

#[test]
fn mounted_json_services_use_original_bytes_and_explicit_body_line_policy() {
    for wrapper in [
        YamlFrontmatterLanguage::with_json(json_language().clone()),
        YamlFrontmatterLanguage::new(NativeLanguage::Json),
    ] {
        for line in include_str!("fixtures/yaml_frontmatter_json_services.jsonl").lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            let name = row["name"].as_str().unwrap();
            let field = wrapper.state_field(Extension::default());
            let policy = row["separator"]
                .as_str()
                .map_or_else(Extension::default, |p| LINE_SEPARATOR.of(p.to_owned()));
            let options = bracket_matching(BracketMatchingOptions {
                brackets: Some(Arc::from(row["config"]["brackets"].as_str().unwrap())),
                max_scan_distance: Some(byte(&row["config"]["maxScanDistance"])),
                ..Default::default()
            });
            let mut state = EditorState::with_extensions(
                row["before"]["raw"].as_str().unwrap(),
                Extension::group([field.extension(), policy, options, close_brackets()]),
            )
            .unwrap();
            verify(&mut state, &field, &row["before"], name);
            let mut old = state.clone();
            let at = byte(&row["edit"][0]);
            let change =
                ChangeSet::single(Change::new(at..at + 1, row["edit"][1].as_str().unwrap()))
                    .unwrap();
            state.update(Transaction::new(change)).unwrap();
            verify(&mut state, &field, &row["after"], name);
            verify(&mut old, &field, &row["before"], name);
        }
    }
}

#[test]
fn json_body_policy_survives_removing_frontmatter_after_reconfiguration() {
    let row: Value = serde_json::from_str(
        include_str!("fixtures/yaml_frontmatter_json_services.jsonl")
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let raw = row["before"]["raw"].as_str().unwrap();
    let slot = Compartment::new();
    let wrapper = YamlFrontmatterLanguage::with_json(json_language().clone())
        .state_field(Extension::default());
    let mut state = EditorState::with_extensions(
        raw,
        Extension::group([slot.of(Extension::default()), wrapper.extension()]),
    )
    .unwrap();
    let at = 42;
    let query = |state: &EditorState, pos| {
        get_indentation(state, pos, IndentOptions::default(), None).unwrap()
    };
    let retained = state.clone();
    assert_eq!(query(&retained, at), Some(8));
    state
        .update(
            Transaction::default()
                .with_effects([slot.reconfigure(LINE_SEPARATOR.of("||".to_owned()))]),
        )
        .unwrap();
    assert_eq!(query(&state, at), Some(4));
    let end = byte(&row["before"]["bodyStart"]) + 1;
    let changes = ChangeSet::single(Change::new(0..end, " ")).unwrap();
    state.update(Transaction::new(changes)).unwrap();
    assert_eq!(query(&state, at - end + 1), Some(4));
    assert_eq!(query(&retained, at), Some(8));
    let body = state.context().field(&wrapper).unwrap().unwrap();
    assert_eq!(body.as_ref().as_ref().unwrap().body_range().start, 0);
    assert_eq!(state.text().as_str(), format!(" {}", &raw[end..]));
}
