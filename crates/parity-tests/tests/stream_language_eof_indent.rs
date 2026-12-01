use std::{borrow::Cow, cell::Cell, rc::Rc};

use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{IndentOptions, StreamDocument, StreamLanguage, StreamSettings},
    stream_parser::{StreamParser, StringStream},
};
use serde_json::{Value, json};

struct Counter(Rc<Cell<usize>>);

impl StreamParser for Counter {
    type State = usize;

    fn start_state(&self, _: usize) -> usize {
        0
    }

    fn blank_line(&self, state: &mut usize, _: usize) {
        *state += 100;
    }

    fn token(&self, stream: &mut StringStream<'_>, state: &mut usize) -> Option<Cow<'_, str>> {
        if stream.peek() == Some('#') {
            stream.skip_to_end();
        } else {
            stream.next();
        }
        self.0.set(self.0.get() + 1);
        *state += 1;
        Some("keyword".into())
    }

    fn indent(&self, state: &usize, _: &str, _: usize) -> Option<usize> {
        Some(*state)
    }
}

fn eof(doc: &StreamDocument<'_, Counter>, reads: &Cell<usize>) -> Value {
    reads.set(0);
    let column = doc
        .indentation(doc.text().len(), IndentOptions::default())
        .unwrap();
    json!({"column": column, "reads": reads.get()})
}

#[test]
fn eof_indentation_uses_the_saved_final_stream_state() {
    let reads = Rc::new(Cell::new(0));
    let language = StreamLanguage::new(Counter(reads.clone()));
    let parse = |source: &str| {
        language
            .parse(Text::new(source), StreamSettings::default())
            .unwrap()
    };
    for line in include_str!("fixtures/stream_language_eof_indent.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let prefix = row["prefix"].as_str().unwrap();
        let atom = row["atom"].as_str().unwrap();
        let count = usize::try_from(row["count"].as_u64().unwrap()).unwrap();
        let suffix = row["suffix"].as_str().unwrap();
        let source = format!("{prefix}{}{suffix}", atom.repeat(count));
        let mut doc = parse(&source);
        assert_eq!(eof(&doc, &reads), row["cold"], "{} cold", row["name"]);
        if let Some(append) = row["edit"]["append"].as_str() {
            let at = usize::try_from(row["edit"]["at"].as_u64().unwrap()).unwrap();
            assert_eq!(at, source.len());
            doc.apply_changes(&ChangeSet::single(Change::new(at..at, append)).unwrap())
                .unwrap();
            let edited = source + append;
            assert_eq!(doc.text().as_str(), edited);
            assert_eq!(eof(&doc, &reads), row["edited"], "{} edited", row["name"]);
            assert_eq!(
                eof(&parse(&edited), &reads),
                row["edited"],
                "{} fresh after edit",
                row["name"]
            );
        }
    }
}
