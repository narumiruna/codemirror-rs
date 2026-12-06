use std::sync::{Arc, Mutex};

use codemirror_rs::{
    ConfigurationError, EditError,
    autocomplete::utf16::{
        Completion, CompletionSourceResult, PickedCompletion, completion_sources_at,
    },
    language::{
        jinja::{
            TemplateUnitCompletionConfig, jinja_completion_source_utf16,
            jinja_completion_source_with_utf16, jinja_language, jinja_syntax_utf16,
        },
        lezer::GROUP,
    },
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionSpec,
    },
};
use serde_json::{Value, json};

fn option(label: impl IntoIterator<Item = u16>, kind: &str) -> Arc<PickedCompletion> {
    let label: Vec<_> = label.into_iter().collect();
    let kind: Vec<_> = kind.encode_utf16().collect();
    let mut option = Completion::new(&label);
    option.kind = Some(&kind);
    Arc::new((&option).into())
}

fn capture(
    state: &EditorState,
    samples: &[Vec<u16>],
    catalogs: &[Value],
    result: Option<CompletionSourceResult>,
) -> Value {
    result.map_or(Value::Null, |result| {
        let options = Value::Array(
            result
                .options
                .iter()
                .map(|option| {
                    let kind = option
                        .kind
                        .as_deref()
                        .map(|kind| String::from_utf16(kind).unwrap());
                    json!([option.label, kind])
                })
                .collect(),
        );
        let catalog = catalogs.iter().position(|value| *value == options);
        let valid = result.valid_for.as_ref().map(|valid| {
            samples
                .iter()
                .map(|sample| valid(sample, 0..sample.len(), state))
                .collect::<Vec<_>>()
        });
        json!({"from": result.from, "to": result.to, "filter": result.filter,
            "catalog": catalog, "valid": valid})
    })
}

#[test]
fn matches_pinned_jinja_outer_completion() {
    let mut lines = include_str!("fixtures/jinja_outer_unit_completion.jsonl").lines();
    let header: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let catalogs = header["catalogs"].as_array().unwrap();
    let samples = serde_json::from_value::<Vec<Vec<u16>>>(header["samples"].clone()).unwrap();
    let language = jinja_language()
        .with_html_overlay()
        .configure(None, Some("configured-jinja"));
    let mut failures = Vec::new();
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        let position = row["cursor"].as_u64().unwrap() as usize;
        let explicit = row["explicit"].as_bool().unwrap();
        let lines = serde_json::from_value::<Vec<Vec<u16>>>(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let paths = Arc::new(Mutex::new(Vec::new()));
        let config = TemplateUnitCompletionConfig {
            tags: Arc::new([
                option("raw".encode_utf16(), "custom"),
                option("tag".encode_utf16().chain([0xd800]), "keyword"),
            ]),
            variables: Arc::new([
                option("caller".encode_utf16(), "custom"),
                option("expr".encode_utf16().chain([0xdfff]), "variable"),
            ]),
            properties: Some({
                let paths = paths.clone();
                Arc::new(move |path, state, at, requested| {
                    assert_eq!(state.selection().main().head(), at);
                    assert_eq!(at, position);
                    assert_eq!(requested, explicit);
                    paths.lock().unwrap().push(path.to_vec());
                    let label = path.join(&u16::from(b'.')).into_iter().chain([0xd800]);
                    vec![option(label, "property")]
                })
            }),
            ..Default::default()
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(position, position),
            Extension::group([
                StateConfig::default().with_line_separator(&[58, 58]).into(),
                language
                    .utf16_extension_with_completion(jinja_completion_source_with_utf16(config)),
            ]),
        )
        .unwrap();
        let capture = |result| capture(&state, &samples, catalogs, result);
        let stock = capture(jinja_completion_source_utf16()(&state, position, explicit).unwrap());
        let registered = Value::Array(
            completion_sources_at(&state, position)
                .unwrap()
                .iter()
                .map(|source| capture(source(&state, position, explicit).unwrap()))
                .collect(),
        );
        let syntax = jinja_syntax_utf16(&state).unwrap().unwrap();
        for (field, actual) in [
            ("language", json!(syntax.name())),
            ("stock", stock),
            ("registered", registered),
            ("paths", json!(*paths.lock().unwrap())),
        ] {
            if actual != row[field] {
                failures.push(format!(
                    "{} ({}) {field}: expected {}, got {actual}",
                    row["name"], row["node"], row[field]
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn stock_registration_keeps_the_strict_handle_and_its_snapshot() {
    let language = jinja_language()
        .configure(Some(true), Some("strict-jinja"))
        .with_node_props(&[GROUP.add(|row| row.is_top().then(|| vec!["custom".into()]))]);
    let slot = Compartment::new();
    let text: Vec<_> = "{{ var }}".encode_utf16().collect();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&text),
        EditorSelection::single(6, 6),
        slot.of(language.utf16_extension()),
    )
    .unwrap();
    let syntax = jinja_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(syntax.name(), "strict-jinja");
    assert_eq!(syntax.tree().root().prop(&GROUP).unwrap(), &["custom"]);
    assert!(syntax.html_overlay().is_none());
    assert!(completion_sources_at(&state, 6).unwrap().is_empty());

    let source = jinja_completion_source_utf16();
    let extension = language.utf16_extension_with_completion(source.clone());
    let next = state
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(extension.clone())],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &syntax,
        &jinja_syntax_utf16(&next).unwrap().unwrap()
    ));
    let sources = completion_sources_at(&next, 6).unwrap();
    assert_eq!(sources.len(), 1);
    assert!(Arc::ptr_eq(&sources[0], source));
    assert_eq!(sources[0](&next, 6, false).unwrap().unwrap().from, 3);

    assert!(matches!(
        EditorState::new_with_extensions(
            TextInput::Units(&[123, 123]),
            EditorSelection::single(0, 0),
            extension,
        ),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            _
        )))
    ));
}
