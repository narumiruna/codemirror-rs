use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Assoc,
    autocomplete::{
        brackets::utf16::CloseBracketData,
        utf16::{
            Completion, CompletionSource, CompletionSourceResult, PickedCompletion,
            completion_sources_at,
        },
    },
    language::{
        jinja::{
            TemplateUnitCompletionConfig, jinja_completion_source_with_utf16, jinja_syntax_utf16,
            jinja_utf16_extension, jinja_utf16_with_completion,
        },
        liquid::{
            liquid_completion_source_with_utf16, liquid_syntax_utf16, liquid_utf16_extension,
            liquid_utf16_with_completion,
        },
    },
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionSpec, view::EditorView,
    },
};
use serde_json::{Value, json};

#[test]
fn configured_bundle_keeps_parser_and_updates_the_registered_source() {
    for (stock, configured) in [
        (
            jinja_utf16_extension(),
            jinja_utf16_with_completion as fn(_) -> _,
        ),
        (
            liquid_utf16_extension(),
            liquid_utf16_with_completion as fn(_) -> _,
        ),
    ] {
        let syntax = |state: &EditorState| {
            jinja_syntax_utf16(state)
                .unwrap()
                .or(liquid_syntax_utf16(state).unwrap())
                .unwrap()
        };
        let slot = Compartment::new();
        let text: Vec<_> = "{{ var }}".encode_utf16().collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&text),
            EditorSelection::single(6, 6),
            slot.of(stock),
        )
        .unwrap();
        let snapshot = syntax(&state);
        let custom = option(&[0xd800, 120], "keyword");
        let next = state
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(configured(TemplateUnitCompletionConfig {
                    variables: Arc::new([custom.clone()]),
                    ..Default::default()
                }))],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        assert!(Arc::ptr_eq(&snapshot, &syntax(&next)));
        let source = |state: &EditorState| {
            let sources = completion_sources_at(state, 6).unwrap();
            assert_eq!(sources.len(), 1);
            sources[0](state, 6, false).unwrap().unwrap()
        };
        assert!(Arc::ptr_eq(&source(&next).options[0], &custom));
        assert!(!Arc::ptr_eq(&source(&state).options[0], &custom));
    }
}

#[test]
fn native_stock_bundles_accept_percent_brace_input() {
    for ext in [jinja_utf16_extension(), liquid_utf16_extension()] {
        let state = EditorState::new_with_extensions(
            TextInput::Units(&[123, 125]),
            EditorSelection::single(1, 1),
            ext,
        )
        .unwrap();
        let mut view = EditorView::new(state);
        let insert = Text::from_units(&[37]).unwrap();
        let update = view.apply_input(1..1, &insert, None).unwrap().unwrap();
        assert_eq!(update.transactions().len(), 1);
        assert_eq!(view.state().text().to_units(), [123, 37, 37, 125]);
        assert_eq!(view.state().selection().main().head(), 2);
    }
}

fn option(label: &[u16], kind: &str) -> Arc<PickedCompletion> {
    let kind: Vec<_> = kind.encode_utf16().collect();
    let mut option = Completion::new(label);
    option.kind = Some(&kind);
    Arc::new((&option).into())
}

fn result(state: &EditorState, words: &[Vec<u16>], found: Option<CompletionSourceResult>) -> Value {
    found.map_or(Value::Null, |result| {
        let choices: Vec<_> = result.options.iter().map(|option| {
            json!([option.label, option.kind.as_deref().map(|kind| String::from_utf16(kind).unwrap())])
        }).collect();
        let valid = result.valid_for.as_ref().map(|valid| {
            words.iter().map(|word| valid(word, 0..word.len(), state)).collect::<Vec<_>>()
        });
        json!({"from": result.from, "to": result.to, "filter": result.filter, "options": choices, "valid": valid})
    })
}

#[test]
fn exact_template_completion_and_stock_bundle_routing() {
    for line in include_str!("fixtures/template_unit_completion.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let label = format!("{}: {} ({})", row["grammar"], row["name"], row["node"]);
        let (bundle, configured): (_, fn(TemplateUnitCompletionConfig) -> CompletionSource) =
            if row["grammar"] == "jinja" {
                (jinja_utf16_extension(), jinja_completion_source_with_utf16)
            } else {
                (
                    liquid_utf16_extension(),
                    liquid_completion_source_with_utf16,
                )
            };
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let position = row["cursor"].as_u64().unwrap() as usize;
        let explicit = row["explicit"].as_bool().unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(position, position),
            Extension::group([
                StateConfig::default().with_line_separator(&[58, 58]).into(),
                bundle,
            ]),
        )
        .unwrap();
        let paths = Arc::new(Mutex::new(Vec::new()));
        let direct = configured(TemplateUnitCompletionConfig {
            tags: Arc::new([option(&[102, 105, 114, 115, 116, 0xdfff], "keyword")]),
            variables: Arc::new([option(&[101, 120, 116, 114, 97, 0xd801], "keyword")]),
            filters: Arc::new([option(&[99, 117, 115, 116, 111, 109, 0xd800], "function")]),
            properties: Some({
                let paths = paths.clone();
                Arc::new(move |path, state, at, requested| {
                    assert_eq!(state.selection().main().head(), at);
                    assert_eq!(at, position);
                    assert_eq!(requested, explicit);
                    paths.lock().unwrap().push(path.to_vec());
                    let mut label = path.join(&0x2666);
                    label.extend([0x21d2, 0xd800]);
                    vec![option(&label, "property")]
                })
            }),
        });
        let words: Vec<Vec<u16>> = serde_json::from_value(row["words"].clone()).unwrap();
        let actual = result(&state, &words, direct(&state, position, explicit).unwrap());
        assert_eq!(actual, row["direct"], "{label} configured source");
        assert_eq!(
            json!(*paths.lock().unwrap()),
            row["paths"],
            "{label} property paths"
        );
        let sources = completion_sources_at(&state, position).unwrap();
        let expected = row["sources"].as_array().unwrap();
        assert_eq!(sources.len(), expected.len(), "{label} source count");
        for (source, expected) in sources.iter().zip(expected) {
            assert_eq!(
                result(&state, &words, source(&state, position, explicit).unwrap()),
                *expected,
                "{label} registered source"
            );
        }
        let brackets = state
            .language_data_at::<CloseBracketData>("closeBrackets", position, Assoc::Before)
            .unwrap();
        let tokens = brackets
            .first()
            .and_then(|data| data.brackets.as_ref())
            .map(|tokens| {
                tokens
                    .iter()
                    .map(|token| String::from_utf16(token).unwrap())
                    .collect::<Vec<_>>()
            });
        assert_eq!(json!(tokens), row["brackets"], "{label} bracket data");
    }
}
