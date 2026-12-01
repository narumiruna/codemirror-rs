use codemirror_rs::{
    Assoc, Text,
    language::{IndentContext, IndentOptions, StreamSettings},
};
use serde_json::{Value, json};

#[test]
fn indentation_lookahead_matches_pinned_utf16_and_preserves_utf8_boundaries() {
    for line in include_str!("fixtures/language_indent_lookahead.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let text = Text::new(row["source"].as_str().unwrap());
        let position = row["position"].as_u64().unwrap().try_into().unwrap();
        let opts = IndentOptions {
            simulate_break: row["simulated"].as_u64().map(|at| at.try_into().unwrap()),
            simulate_double_break: row["double"].as_bool().unwrap_or_default(),
            ..IndentOptions::default()
        };
        let cx = IndentContext::new(&text, position, StreamSettings::default(), opts).unwrap();
        let bias = if row["bias"].as_i64().unwrap() < 0 {
            Assoc::Before
        } else {
            Assoc::After
        };
        let actual = cx.text_after_pos(position, bias).unwrap();
        assert_eq!(
            actual,
            row["scalarPrefix"].as_str().unwrap(),
            "{}",
            row["name"]
        );
        let units: Vec<_> = cx.text_after_pos_utf16(position, bias).unwrap().collect();
        assert_eq!(json!(units), row["units"], "{}", row["name"]);
    }
}
