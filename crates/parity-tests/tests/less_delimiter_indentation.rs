use std::num::NonZeroUsize;

use codemirror_rs::{
    Text,
    language::{IndentOptions, StreamSettings, less::LessDocument},
};
use serde_json::{Value, json};

#[test]
fn aligns_less_indentation_with_same_line_delimiters() {
    let settings = StreamSettings {
        indent_unit: 3,
        tab_size: NonZeroUsize::new(8).unwrap(),
    };
    for line in include_str!("fixtures/less_delimiter_indentation.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let doc = LessDocument::parse(Text::new(row["source"].as_str().unwrap()));
        let position = row["position"].as_u64().unwrap().try_into().unwrap();
        let options = [
            IndentOptions::default(),
            IndentOptions {
                simulate_break: Some(position),
                ..IndentOptions::default()
            },
            IndentOptions {
                simulate_break: Some(position),
                simulate_double_break: true,
                ..IndentOptions::default()
            },
        ];
        let columns = options.map(|opt| doc.indentation(position, settings, opt));
        assert_eq!(json!(columns), row["columns"], "{}", row["name"]);
    }
}
