use std::{borrow::Cow, cell::RefCell};

use codemirror_rs::{
    Text,
    language::{IndentOptions, StreamLanguage, StreamSettings},
    stream_parser::{StreamParser, StringStream},
};
use serde_json::{Value, json};

struct IndentSum;

impl StreamParser for IndentSum {
    type State = usize;

    fn start_state(&self, _: usize) -> usize {
        0
    }

    fn token(&self, stream: &mut StringStream<'_>, sum: &mut usize) -> Option<Cow<'_, str>> {
        *sum += stream.indentation();
        stream.skip_to_end();
        Some("keyword".into())
    }

    fn indent(&self, sum: &usize, _: &str, _: usize) -> Option<usize> {
        Some(*sum)
    }
}

#[test]
fn override_queries_resume_from_the_first_overridden_line() {
    for row in include_str!("fixtures/stream_language_indent_overrides.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let text = Text::new(row["doc"].as_str().unwrap());
        let language = StreamLanguage::new(IndentSum);
        let doc = language.parse(text, StreamSettings::default()).unwrap();
        for query in row["queries"].as_array().unwrap() {
            let at: usize = serde_json::from_value(query["at"].clone()).unwrap();
            let calls = RefCell::new(Vec::new());
            let column = doc
                .indentation(
                    at,
                    IndentOptions {
                        override_indentation: Some(&|start| {
                            calls.borrow_mut().push(start);
                            Some(9)
                        }),
                        ..IndentOptions::default()
                    },
                )
                .unwrap();
            assert_eq!(
                json!({"at": at, "result": column, "calls": calls.into_inner()}),
                *query,
                "{} at {at}",
                row["name"]
            );
        }
    }
}
