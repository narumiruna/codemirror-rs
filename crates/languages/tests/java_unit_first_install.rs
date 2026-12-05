use std::sync::Arc;

use codemirror_languages::{
    language::{java::java_syntax_utf16, json::json_syntax_utf16, lezer::ParseError},
    language_data::{java_language, json_language},
};
use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{
        CandidateFilterResult, ChangePermission, ChangeSpec, Compartment, EditorSelection,
        EditorState, Extension, StateConfig, TextInput, TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn strict_error_offset(error: EditError) -> usize {
    let EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken {
        offset,
        ..
    })) = error
    else {
        panic!("expected a strict syntax error, got {error:?}");
    };
    offset
}

#[test]
fn strict_java_json_switches_match_the_pinned_state() {
    let java = java_language().configure(None, Some(true), None);
    let json = json_language().configure(Some(true), None);
    let extension = |name: &str| match name {
        "java" => java.utf16_extension(),
        "json" => json.utf16_extension(),
        "bare" => Extension::default(),
        _ => panic!("unknown language: {name}"),
    };
    for line in include_str!("fixtures/java_unit_first_install.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let from = row["from"].as_str().unwrap();
        let to = row["to"].as_str().unwrap();
        let preinstalled = row["preinstalled"].as_bool().unwrap();
        let slot = Compartment::new();
        let start_extensions = if preinstalled {
            Extension::group([extension(from), extension(to)])
        } else {
            extension(from)
        };
        let config = match row["hook"].as_str() {
            Some("reject-change") => {
                StateConfig::default().with_change_filter(|_, _| ChangePermission::Reject)
            }
            Some("read-state") => StateConfig::default().with_candidate_filter(|candidate| {
                candidate.state()?;
                Ok(CandidateFilterResult::Keep)
            }),
            None => StateConfig::default(),
            hook => panic!("unknown hook: {hook:?}"),
        };
        let doc: Vec<_> = row["doc"].as_str().unwrap().encode_utf16().collect();
        let start = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            Extension::group([slot.of(start_extensions), config.into()]),
        )
        .unwrap();
        let old_java = java_syntax_utf16(&start).unwrap();
        let old_json = json_syntax_utf16(&start).unwrap();
        assert_eq!(old_java.is_some(), from == "java", "{line}");
        assert_eq!(old_json.is_some(), from == "json", "{line}");
        let insert = row["insert"]
            .as_str()
            .map(|text| text.encode_utf16().collect::<Vec<_>>());
        let changes: Vec<_> = insert
            .as_deref()
            .map(|units| ChangeSpec {
                range: 0..doc.len(),
                insert: TextInput::Units(units),
            })
            .into_iter()
            .collect();
        let prepared = start.prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&changes)),
            selection: Some(&EditorSelection::single(1, 1)),
            effects: &[slot.reconfigure(extension(to))],
            ..TransactionSpec::default()
        }]);
        let outcome = match prepared {
            Err(error) => json!({"phase": "prepare", "offset": strict_error_offset(error)}),
            Ok(candidate) => match candidate.state() {
                Err(error) => {
                    assert_eq!(candidate.apply().unwrap_err(), error, "{line}");
                    json!({"phase": "state", "offset": strict_error_offset(error)})
                }
                Ok(resolved) => {
                    let resolved = resolved.clone();
                    let applied = candidate.apply().unwrap();
                    assert!(resolved.same_snapshot(&applied.state), "{line}");
                    assert_eq!(applied.state.selection().main().head(), 1, "{line}");
                    assert_eq!(
                        applied.inverse.apply(applied.state.text()).unwrap(),
                        *start.text()
                    );
                    let java = java_syntax_utf16(&applied.state).unwrap();
                    let json = json_syntax_utf16(&applied.state).unwrap();
                    assert_eq!(java.is_some(), to == "java", "{line}");
                    assert_eq!(json.is_some(), to == "json", "{line}");
                    let (text, tree) = if let Some(syntax) = &java {
                        (syntax.text(), syntax.tree())
                    } else {
                        let syntax = json.as_ref().unwrap();
                        (syntax.text(), syntax.tree())
                    };
                    assert_eq!(text, applied.state.text(), "{line}");
                    assert_eq!(tree.root().range(), 0..text.len(), "{line}");
                    json!({"root": tree.root().name(), "resultDoc": String::from_utf16(&text.to_units()).unwrap()})
                }
            },
        };
        let expected = if row["root"].is_string() {
            json!({"root": row["root"], "resultDoc": row["resultDoc"]})
        } else {
            json!({"phase": row["phase"], "offset": row["offset"]})
        };
        assert_eq!(outcome, expected, "{line}");
        assert_eq!(start.text().to_units(), doc, "{line}");
        assert_eq!(start.selection().main().head(), 0, "{line}");
        if let Some(old) = old_java {
            assert!(Arc::ptr_eq(
                &old,
                &java_syntax_utf16(&start).unwrap().unwrap()
            ));
        }
        if let Some(old) = old_json {
            assert!(Arc::ptr_eq(
                &old,
                &json_syntax_utf16(&start).unwrap().unwrap()
            ));
        }
    }
}

#[test]
fn strict_java_rejects_invalid_initial_text() {
    let java = java_language().configure(None, Some(true), None);
    let start = EditorState::new_with_extensions(
        TextInput::Units(&[u16::from(b'['), u16::from(b']')]),
        EditorSelection::single(0, 0),
        java.utf16_extension(),
    );
    assert_eq!(strict_error_offset(start.unwrap_err()), 0);
}
