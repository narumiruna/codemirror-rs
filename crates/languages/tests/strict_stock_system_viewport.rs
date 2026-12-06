use std::num::NonZeroUsize;

use codemirror_languages::{
    language::java::JavaTop,
    language_data::{java_language, rust_language, wast_language},
};
use codemirror_state::{
    ConfigurationError, EditError, SyntaxError,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, Extension, TextInput, TransactionChanges,
        TransactionSpec,
    },
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};

fn run(case: &Value, extension: Extension) -> Result<EditorState, EditError> {
    let mut source: Vec<_> = case["source"].as_str().unwrap().encode_utf16().collect();
    let padding = case["padding"].as_u64().unwrap() as usize;
    if padding != 0 {
        let offset = source.len() - 1;
        source.splice(offset..offset, std::iter::repeat_n(32, padding));
    }
    let state = EditorState::new_with_extensions(
        TextInput::Units(&source),
        EditorSelection::single(0, 0),
        extension,
    )?;
    let change: Option<(usize, usize, String)> =
        serde_json::from_value(case["change"].clone()).unwrap();
    let Some((from, to, insert)) = change else {
        return Ok(state);
    };
    let units: Vec<_> = insert.encode_utf16().collect();
    let mut view = EditorView::new(state.clone());
    let result = view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range: from..to,
            insert: TextInput::Units(&units),
        }])),
        ..TransactionSpec::default()
    }]);
    if result.is_err() {
        assert!(view.state().same_snapshot(&state));
    } else {
        source.splice(from..to, units);
        assert_eq!(view.state().text().to_units(), source);
    }
    result.map(|_| view.state().clone())
}

#[test]
fn strict_stock_creation_and_edits_match_pinned_editor_state() {
    let rounds = NonZeroUsize::new(64).unwrap();
    for line in include_str!("fixtures/strict_stock_system_viewport.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let language = case["language"].as_str().unwrap();
        let top = case["top"].as_str();
        let name = case["name"].as_str().unwrap();
        let context = format!("{language} {top:?}: {name}");
        macro_rules! extensions {
            ($strict:expr) => {{
                let strict = $strict;
                (
                    strict.stock_viewport_extension_utf16(rounds),
                    strict.viewport_extension_utf16(),
                    strict.stock_viewport_extension_utf16(NonZeroUsize::MIN),
                )
            }};
        }
        let (stock, cold, limited) = match (language, top) {
            ("java", Some("Program")) => {
                extensions!(java_language().configure(Some(JavaTop::Program), Some(true), None))
            }
            ("java", Some("ClassContent")) => extensions!(java_language().configure(
                Some(JavaTop::ClassContent),
                Some(true),
                None
            )),
            ("rust", None) => extensions!(rust_language().configure(Some(true), None)),
            ("wast", None) => extensions!(wast_language().configure(Some(true), None)),
            _ => panic!("unknown language or top: {context}"),
        };
        let actual = match run(&case, stock) {
            Ok(state) => json!({"length": state.text().len()}),
            Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                SyntaxError::UnexpectedToken { offset, .. },
            ))) => json!({"offset": offset}),
            Err(error) => panic!("{context}: {error:?}"),
        };
        assert_eq!(actual, case["result"], "{context}");
        assert!(run(&case, cold).is_ok(), "cold {context}");
        if !case["change"].is_null() {
            assert!(run(&case, limited).is_ok(), "limited {context}");
        }
    }
}
