use std::{borrow::Cow, cell::Cell, rc::Rc};

use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{StreamDocument, StreamLanguage, StreamSettings},
    stream_parser::{StreamParser, StringStream},
};
use serde_json::{Value, json};

#[derive(Default)]
struct Counter(Rc<Cell<usize>>);

impl StreamParser for Counter {
    type State = usize;

    fn start_state(&self, _: usize) -> usize {
        0
    }

    fn blank_line(&self, state: &mut usize, _: usize) {
        *state += 1;
    }

    fn token(&self, stream: &mut StringStream<'_>, state: &mut usize) -> Option<Cow<'_, str>> {
        self.0.set(self.0.get() + 1);
        let ch = stream.next().unwrap();
        if ch == '!' {
            return Some(
                if state.is_multiple_of(2) {
                    "number"
                } else {
                    "string"
                }
                .into(),
            );
        }
        *state += 1;
        let style = match ch {
            '#' => {
                stream.skip_to_end();
                "comment"
            }
            '_' => return None,
            'y' => "number",
            _ => "keyword",
        };
        Some(style.into())
    }
}

fn ranges(document: &StreamDocument<'_, Counter>) -> Vec<Value> {
    document
        .tokens(0..document.text().len())
        .unwrap()
        .map(|token| json!([token.tags[0].name(), token.range.start, token.range.end]))
        .collect()
}

#[test]
fn native_stream_lines_stop_after_the_first_token_start_beyond_10000_units() {
    for line in include_str!("fixtures/stream_language_line_limit.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let count = usize::try_from(row["count"].as_u64().unwrap()).unwrap();
        let source = format!(
            "{}{}{}!",
            row["base"].as_str().unwrap().repeat(count),
            row["tail"].as_str().unwrap(),
            row["ending"].as_str().unwrap()
        );
        let calls = Rc::new(Cell::new(0));
        let language = StreamLanguage::new(Counter(calls.clone()));
        let document = language
            .parse(Text::new(source), StreamSettings::default())
            .unwrap();
        assert_eq!(json!(ranges(&document)), row["ranges"], "{}", row["name"]);
        assert_eq!(json!(calls.get()), row["calls"], "{}", row["name"]);
    }
}

#[test]
fn an_edit_can_move_a_previously_skipped_token_inside_the_limit() {
    let language = StreamLanguage::new(Counter::default());
    let settings = StreamSettings::default();
    let source = format!("prefix\r\n{}yyyyy\r\n!", "x".repeat(10_002));
    let mut document = language.parse(Text::new(source), settings).unwrap();
    let marker = document.text().len() - 1;
    assert_eq!(
        document
            .tokens(marker..marker + 1)
            .unwrap()
            .next()
            .unwrap()
            .tags[0]
            .name(),
        "number"
    );
    let edit = ChangeSet::single(Change::new(8..18, "")).unwrap();
    document.apply_changes(&edit).unwrap();
    let fresh = language.parse(document.text().clone(), settings).unwrap();
    assert_eq!(ranges(&document), ranges(&fresh));
    let marker = document.text().len() - 1;
    assert_eq!(
        document
            .tokens(marker..marker + 1)
            .unwrap()
            .next()
            .unwrap()
            .tags[0]
            .name(),
        "string"
    );
}
