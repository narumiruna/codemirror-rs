use codemirror_rs::{
    EditError, EditorState, Extension, LINE_SEPARATOR, Text as ByteText,
    language::json::{
        JsonUnitDiagnostic, json_parse_linter_utf16, json_pinned_state_linter, json_state_linter,
    },
    utf16::Text,
};
use serde_json::{Value, json};

#[test]
fn lint_matches_the_pinned_json_package_on_lossless_text() {
    for record in include_str!("fixtures/json_utf16_lint.jsonl").lines() {
        let row: Value = serde_json::from_str(record).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let slices = lines.iter().map(Vec::as_slice).collect::<Vec<_>>();
        let text = Text::from_lines(&slices).unwrap();
        compare(json_parse_linter_utf16(&text), &row);
        let Ok(utf8) = slices
            .iter()
            .map(|line| String::from_utf16(line))
            .collect::<Result<Vec<_>, _>>()
        else {
            continue;
        };
        let lines: Vec<_> = utf8.iter().map(String::as_str).collect();
        let indexed =
            EditorState::create_from_text(ByteText::from_lines(&lines), None, Extension::default())
                .unwrap();
        compare(json_pinned_state_linter(&indexed), &row);
        let explicit =
            EditorState::create(lines.join("||"), None, LINE_SEPARATOR.of("||".into())).unwrap();
        compare(json_pinned_state_linter(&explicit), &row);
        if lines.iter().all(|line| !line.contains(['\r', '\n'])) {
            for separator in ["\n", "\r\n", "\r"] {
                let raw = EditorState::new(lines.join(separator));
                compare(json_pinned_state_linter(&raw), &row);
            }
        }
    }
}

#[test]
fn checked_byte_lint_keeps_validator_ranges() {
    let state = EditorState::new("?at position 2");
    assert_eq!(json_state_linter(&state)[0].range, 0..0);
    assert_eq!(
        json_pinned_state_linter(&state).unwrap().unwrap().position,
        2
    );
}

fn compare(result: Result<Option<JsonUnitDiagnostic>, EditError>, row: &Value) {
    match result {
        Ok(diagnostic) => {
            assert_eq!(row["error"], Value::Null, "{}", row["name"]);
            let actual = diagnostic.map_or(Value::Null, |d| {
                json!({"from": d.position, "to": d.position, "severity": "error", "message": d.message})
            });
            assert_eq!(actual, row["diagnostic"], "{}", row["name"]);
        }
        Err(error) => {
            assert_eq!(error, EditError::InvalidRange);
            assert_eq!(row["error"], "RangeError", "{}", row["name"]);
        }
    }
}
