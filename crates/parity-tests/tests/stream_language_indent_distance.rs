use std::{borrow::Cow, cell::Cell};

use codemirror_rs::{
    Text,
    language::{IndentOptions, StreamLanguage, StreamSettings},
    stream_parser::{StreamParser, StringStream},
};
use serde_json::{Value, json};

struct Counter<'a> {
    reads: &'a Cell<usize>,
    indents: &'a Cell<usize>,
}

impl StreamParser for Counter<'_> {
    type State = usize;

    fn start_state(&self, _: usize) -> usize {
        0
    }

    fn token(&self, stream: &mut StringStream<'_>, state: &mut usize) -> Option<Cow<'_, str>> {
        if stream.peek() == Some('#') {
            stream.skip_to_end();
        } else {
            stream.next();
        }
        self.reads.set(self.reads.get() + 1);
        *state += 1;
        Some("keyword".into())
    }

    fn indent(&self, state: &usize, _: &str, _: usize) -> Option<usize> {
        self.indents.set(self.indents.get() + 1);
        Some(*state)
    }
}

#[test]
fn stream_indentation_bounds_midline_replay_in_utf16_units() {
    for line in include_str!("fixtures/stream_language_indent_distance.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let prefix = row["prefix"].as_str().unwrap();
        let atom = row["atom"].as_str().unwrap();
        let count = usize::try_from(row["count"].as_u64().unwrap()).unwrap();
        let suffix = row["suffix"].as_str().unwrap();
        let source = format!("{prefix}{}{suffix}", atom.repeat(count));
        let reads = Cell::new(0);
        let indents = Cell::new(0);
        let language = StreamLanguage::new(Counter {
            reads: &reads,
            indents: &indents,
        });
        let doc = language
            .parse(Text::new(&source), StreamSettings::default())
            .unwrap();
        for query in row["queries"].as_array().unwrap() {
            let byte = usize::try_from(query["byte"].as_u64().unwrap()).unwrap();
            reads.set(0);
            indents.set(0);
            let result = doc.indentation(byte, IndentOptions::default()).unwrap();
            assert_eq!(
                json!({"byte": byte, "column": result, "reads": reads.get(), "indents": indents.get()}),
                *query,
                "{} at byte {byte}",
                row["name"]
            );
        }
    }
}
