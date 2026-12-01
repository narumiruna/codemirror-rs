//! Compare the native stream adapter with the pinned default editor line model.

use std::borrow::Cow;

use codemirror_rs::{
    Assoc, Change, ChangeSet, Text,
    language::{IndentOptions, StreamDocument, StreamLanguage, StreamSettings},
    stream_parser::{StreamParser, StringStream},
};
use serde_json::{Value, json};

struct Counter;

impl StreamParser for Counter {
    type State = usize;

    fn start_state(&self, _: usize) -> usize {
        0
    }

    fn blank_line(&self, state: &mut usize, _: usize) {
        *state += 100;
    }

    fn token(&self, stream: &mut StringStream<'_>, state: &mut usize) -> Option<Cow<'_, str>> {
        let first = stream.sol();
        stream.next();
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

fn observe(doc: &StreamDocument<'_, Counter>, source: &str) -> (Value, Value) {
    assert_eq!(doc.text().as_str(), source);
    let tokens: Vec<_> = doc
        .tokens(0..source.len())
        .unwrap()
        .map(|token| json!([token.tags[0].name(), token.range.start, token.range.end]))
        .collect();
    let indentation: Vec<_> = source
        .char_indices()
        .map(|(byte, _)| byte)
        .chain(std::iter::once(source.len()))
        // The upstream document has no position between the bytes of CRLF.
        .filter(|&byte| !(byte > 0 && source.as_bytes().get(byte - 1..=byte) == Some(b"\r\n")))
        .map(|position| doc.indentation(position, IndentOptions::default()).unwrap())
        .collect();
    (json!(tokens), json!(indentation))
}

#[test]
fn stream_line_endings_match_pinned_highlight_and_indentation_snapshots() {
    let language = StreamLanguage::new(Counter);
    let mut cold = Vec::new();
    let mut edited = Vec::new();
    for row in include_str!("fixtures/stream_language_line_endings.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let snapshots = row["snapshots"].as_array().unwrap();
        let parse = |source| {
            language
                .parse(Text::new(source), StreamSettings::default())
                .unwrap()
        };
        let mut incremental = parse(snapshots[0]["source"].as_str().unwrap());
        for (step, snapshot) in snapshots.iter().enumerate() {
            let source = snapshot["source"].as_str().unwrap();
            let expected = (&snapshot["tokens"], &snapshot["indentation"]);
            let record_mismatch = |failures: &mut Vec<_>, (tokens, indents): (Value, Value)| {
                if (&tokens, &indents) != expected {
                    failures.push((
                        row["name"].as_str().unwrap().to_owned(),
                        step,
                        &tokens != expected.0,
                        &indents != expected.1,
                    ));
                }
            };
            record_mismatch(&mut cold, observe(&parse(source), source));
            if let Some(edit) = snapshot["edit"].as_array() {
                let offset = |i: usize| edit[i].as_u64().unwrap() as usize;
                let change = Change::new(offset(0)..offset(1), edit[2].as_str().unwrap());
                incremental
                    .apply_changes(&ChangeSet::single(change).unwrap())
                    .unwrap();
                record_mismatch(&mut edited, observe(&incremental, source));
            }
        }
    }
    assert!(
        cold.is_empty() && edited.is_empty(),
        "cold: {} {:?}; edited: {} {:?}; (name, step, token mismatch, indent mismatch)",
        cold.len(),
        &cold[..cold.len().min(6)],
        edited.len(),
        &edited[..edited.len().min(6)],
    );
}

#[test]
fn stream_indent_context_uses_projected_lines_but_retains_source_bytes() {
    let language = StreamLanguage::new(Counter).with_indent(|_, _, after, context| {
        assert_eq!(context.text().as_str(), "α\r\t猫x\r\nz");
        let line = context.line_at(context.position(), Assoc::After).unwrap();
        assert_eq!((line.number, line.range, line.text), (2, 3..8, "\t猫x"));
        assert_eq!(after, "猫x");
        assert_eq!(
            context.line_indent(context.position(), Assoc::After),
            Some(6)
        );
        assert_eq!(context.column(context.position(), Assoc::After), Some(6));
        Some(6)
    });
    let doc = language
        .parse(Text::new("α\r\t猫x\r\nz"), StreamSettings::default())
        .unwrap();
    let options = IndentOptions {
        override_indentation: Some(&|start| (start == 3).then_some(6)),
        ..IndentOptions::default()
    };
    assert_eq!(doc.indentation(4, options), Ok(Some(6)));
}
