//! Compare stored stream line boundaries with the pinned editor.

use std::{borrow::Cow, cell::RefCell};

use codemirror_rs::{
    Change, ChangeSet, EditorState, LINE_SEPARATOR, Text,
    language::{IndentOptions, StreamDocument, StreamLanguage, StreamSettings},
    stream_parser::{StreamParser, StringStream},
};
use serde_json::{Value, json};

struct Counter<'a>(&'a RefCell<String>);

impl StreamParser for Counter<'_> {
    type State = usize;

    fn start_state(&self, _: usize) -> usize {
        0
    }

    fn blank_line(&self, state: &mut usize, _: usize) {
        self.0.borrow_mut().push('b');
        *state += 100;
    }

    fn token(&self, stream: &mut StringStream<'_>, state: &mut usize) -> Option<Cow<'_, str>> {
        self.0.borrow_mut().push('t');
        let first = stream.sol();
        if stream.peek() == Some('#') {
            stream.skip_to_end();
        } else {
            stream.next();
        }
        *state += 1;
        Some(
            if first {
                "keyword"
            } else if state.is_multiple_of(2) {
                "number"
            } else {
                "string"
            }
            .into(),
        )
    }

    fn merge_tokens(&self) -> bool {
        false
    }

    fn indent(&self, state: &usize, after: &str, _: usize) -> Option<usize> {
        Some(100 * state + after.chars().count())
    }
}

fn text(doc: &Value) -> Text {
    if let Some(source) = doc.as_str() {
        Text::new(source)
    } else if let Some(lines) = doc.as_array() {
        let lines: Vec<_> = lines.iter().map(|line| line.as_str().unwrap()).collect();
        Text::from_lines(&lines)
    } else {
        EditorState::create(
            doc["input"].as_str().unwrap(),
            None,
            LINE_SEPARATOR.of(doc["separator"].as_str().unwrap().into()),
        )
        .unwrap()
        .text()
        .clone()
    }
}

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn check(
    doc: &StreamDocument<'_, Counter<'_>>,
    snapshot: &Value,
    label: &str,
    calls: &RefCell<String>,
) {
    assert_eq!(doc.text(), &text(&snapshot["doc"]), "{label}: line markers");
    assert_eq!(doc.text().as_str(), snapshot["source"].as_str().unwrap());
    let tokens: Vec<_> = doc
        .tokens(0..doc.text().len())
        .unwrap()
        .map(|token| json!([token.tags[0].name(), token.range.start, token.range.end]))
        .collect();
    assert_eq!(
        json!(tokens),
        snapshot["tokens"],
        "{label}: byte token ranges"
    );
    for query in snapshot["indentation"].as_array().unwrap() {
        let at = byte(&query[0]);
        let before = calls.borrow().len();
        let indent = doc.indentation(at, IndentOptions::default()).unwrap();
        assert_eq!(json!(indent), query[1], "{label}: indentation at byte {at}");
        if at == doc.text().len() {
            assert_eq!(
                calls.borrow().len(),
                before,
                "{label}: no mode replay at EOF"
            );
        }
    }
}

#[test]
fn stream_tokens_and_indent_use_stored_line_boundaries() {
    let calls = RefCell::default();
    let language = StreamLanguage::new(Counter(&calls));
    for row in include_str!("fixtures/stream_language_explicit_text_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let parse = |text| {
            if row["loneCrBreaks"].as_bool() == Some(false) {
                language.parse_with_lone_cr_breaks(text, StreamSettings::default(), false)
            } else {
                language.parse(text, StreamSettings::default())
            }
            .unwrap()
        };
        let snapshots = row["snapshots"].as_array().unwrap();
        let mut incremental = parse(text(&snapshots[0]["doc"]));
        for (step, snapshot) in snapshots.iter().enumerate() {
            calls.borrow_mut().clear();
            let cold = parse(text(&snapshot["doc"]));
            let label = format!("{name}, cold step {step}");
            assert_eq!(
                json!(&*calls.borrow()),
                snapshot["parseCalls"],
                "{label}: token and blank callbacks"
            );
            check(&cold, snapshot, &label, &calls);
            if let Some(edit) = snapshot["edit"].as_array() {
                let change = Change::from_text(byte(&edit[0])..byte(&edit[1]), text(&edit[2]));
                incremental
                    .apply_changes(&ChangeSet::single(change).unwrap())
                    .unwrap();
                check(
                    &incremental,
                    snapshot,
                    &format!("{name}, edit step {step}"),
                    &calls,
                );
            }
        }
    }
}
