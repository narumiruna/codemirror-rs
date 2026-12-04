use std::sync::Arc;

use codemirror_languages::{
    language::json::{json_lint_publication_utf16, json_parse_linter_utf16, json_syntax_utf16},
    language_data::json_language,
};
use codemirror_lint::lint::{
    Severity,
    utf16::{LintDocument, diagnostic, extension},
};
use codemirror_state::{
    EditError,
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionSpec,
    },
};
use serde_json::{Value, json};

fn editor(lines: &[&[u16]], extensions: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(&Text::from_lines(lines).unwrap()),
        EditorSelection::single(0, 0),
        extensions,
    )
    .unwrap()
}

#[test]
fn lossless_source_and_point_lifecycle_match_the_pin_for_valid_geometry() {
    for row in include_str!("fixtures/json_unit_lint_publication.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let lines = lines.iter().map(Vec::as_slice).collect::<Vec<_>>();
        let start = editor(&lines, extension());
        assert!(json_syntax_utf16(&start).unwrap().is_none());
        let raw = json_parse_linter_utf16(start.text());
        if name == "missing line" {
            assert_eq!(row["error"], "RangeError");
            assert_eq!(raw, Err(EditError::InvalidRange));
            assert!(matches!(
                json_lint_publication_utf16(&start),
                Err(EditError::InvalidRange)
            ));
            continue;
        }
        let raw = raw.unwrap().unwrap();
        assert_eq!(
            json!({"from": raw.position, "to": raw.position, "severity": "error", "message": raw.message}),
            row["raw"],
            "{name}"
        );
        if name == "negative" {
            assert_eq!(raw.position, -1);
            assert!(matches!(
                json_lint_publication_utf16(&start),
                Err(EditError::InvalidRange)
            ));
            assert_eq!(diagnostic(&start).unwrap(), None);
            continue;
        }
        if name == "witness" {
            assert_eq!((raw.position, start.text().to_units()[16]), (16, 0xde00));
            assert!(raw.message.contains(&0xd800));
        }
        let mut state = start.clone();
        let mut first = None;
        let mut retained = None;
        for step in row["steps"].as_array().unwrap() {
            let step_name = step["name"].as_str().unwrap();
            let next = if step["publish"] == true {
                let plan = json_lint_publication_utf16(&state).unwrap().unwrap();
                plan.apply(&state).unwrap().state
            } else if !step["edits"].is_null() {
                let edits: Vec<(usize, usize, Vec<u16>)> =
                    serde_json::from_value(step["edits"].clone()).unwrap();
                let specs = edits
                    .iter()
                    .map(|(from, to, insert)| ChangeSpec {
                        range: *from..*to,
                        insert: TextInput::Units(insert),
                    })
                    .collect::<Vec<_>>();
                state.update_specs(&specs, None).unwrap().state
            } else {
                state.clone()
            };
            if step_name == "repair without clearing" {
                assert_eq!(json_parse_linter_utf16(next.text()).unwrap(), None);
            }
            let mut points = Vec::new();
            if let Some(point) = diagnostic(&next).unwrap() {
                let source = &point.diagnostic;
                assert_eq!(source.severity, Severity::Error);
                assert_eq!(source.message, raw.message, "{name}: {step_name}");
                if let Some(first) = &first {
                    assert!(Arc::ptr_eq(first, source));
                } else {
                    first = Some(source.clone());
                    retained = Some((next.clone(), point.clone()));
                }
                points.push(json!([
                    point.position,
                    point.position,
                    source.position,
                    source.position
                ]));
            }
            assert_eq!(json!(points), step["located"], "{name}: {step_name}");
            assert_eq!(
                json!(next.text().to_units()),
                step["units"],
                "{name}: {step_name}"
            );
            if step["fork"] != true {
                state = next;
            }
        }
        let (retained, point) = retained.unwrap();
        assert_eq!(diagnostic(&retained).unwrap(), Some(point));
        assert_eq!(diagnostic(&start).unwrap(), None);
    }
}

#[test]
fn invalid_scans_do_not_clear_a_live_point_or_reject_the_edit() {
    let source: Vec<_> = "?at position 0".encode_utf16().collect();
    let start = editor(&[&source], extension());
    let start = json_lint_publication_utf16(&start)
        .unwrap()
        .unwrap()
        .apply(&start)
        .unwrap()
        .state;
    let point = diagnostic(&start).unwrap().unwrap();
    assert_eq!(point.position, 0);
    for invalid in ["?at line 1 column 0", "?at line 2 column 1"] {
        let units: Vec<_> = invalid.encode_utf16().collect();
        let edited = start
            .update_specs(
                &[ChangeSpec {
                    range: 0..start.text().len(),
                    insert: TextInput::Units(&units),
                }],
                None,
            )
            .unwrap()
            .state;
        assert_eq!(edited.text().to_units(), units);
        assert_eq!(diagnostic(&edited).unwrap(), Some(point.clone()));
        assert!(matches!(
            json_lint_publication_utf16(&edited),
            Err(EditError::InvalidRange)
        ));
    }
}

#[test]
fn json_syntax_is_neither_required_nor_a_lint_revision() {
    let source: Vec<_> = "?at line 2 column 1".encode_utf16().collect();
    let opted_out = editor(&[&source], json_language().utf16_extension());
    assert!(json_syntax_utf16(&opted_out).unwrap().is_some());
    assert!(LintDocument::capture(&opted_out).unwrap().is_none());
    // The missing-line error would be returned if the adapter scanned without opt-in.
    assert!(json_lint_publication_utf16(&opted_out).unwrap().is_none());

    let parser = Compartment::new();
    let state = editor(
        &[&[b'?' as u16]],
        Extension::group([
            parser.of(json_language().viewport_extension_utf16()),
            extension(),
        ]),
    );
    assert!(json_syntax_utf16(&state).unwrap().is_none());
    let plan = json_lint_publication_utf16(&state).unwrap().unwrap();
    let different_parser = json_language().configure(None, Some("replacement"));
    let reconfigured = state
        .resolve_transaction(&[TransactionSpec {
            effects: &[parser.reconfigure(different_parser.utf16_extension())],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    assert!(json_syntax_utf16(&reconfigured).unwrap().is_some());
    let published = plan.apply(&reconfigured).unwrap().state;
    assert_eq!(diagnostic(&published).unwrap().unwrap().position, 0);
    assert_eq!(diagnostic(&state).unwrap(), None);
}
