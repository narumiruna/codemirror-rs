use codemirror_language::{IndentContext, IndentOptions, StreamSettings};
use codemirror_state::{Assoc, Text};
use serde_json::{Value, json};

#[test]
fn simulated_break_getter_and_line_queries_match_the_pin() {
    let byte = |value: &Value| value.as_u64().map(|at| usize::try_from(at).unwrap());
    let rows = include_str!("fixtures/indent_context_simulated_break.jsonl");
    assert_eq!(rows.lines().count(), 11);
    for row in rows.lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let text = Text::new(row["source"].as_str().unwrap());
        let position = byte(&row["position"]).unwrap();
        let bias = match row["bias"].as_i64().unwrap() {
            -1 => Assoc::Before,
            1 => Assoc::After,
            _ => unreachable!(),
        };
        let options = IndentOptions {
            simulate_break: byte(&row["breakAt"]),
            simulate_double_break: row["double"].as_bool().unwrap(),
            ..Default::default()
        };
        let context =
            IndentContext::new(&text, position, StreamSettings::default(), options).unwrap();
        assert_eq!(context.options().simulate_break, options.simulate_break);
        assert_eq!(
            context.at_double_break(),
            options.simulate_double_break && options.simulate_break == Some(position)
        );
        let line = context.line_at(position, bias).unwrap();
        assert_eq!(
            json!({
                "exposedBreak": context.simulated_break(),
                "from": line.range.start,
                "line": line.text,
                "after": context.text_after_pos(position, bias),
                "indent": context.line_indent(position, bias),
                "column": context.column(position, bias),
            }),
            row["expected"],
            "{}",
            row["name"]
        );
    }
}
