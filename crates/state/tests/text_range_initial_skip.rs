//! Initial signed skips observed with @codemirror/state 6.7.6.

use codemirror_state::{EditError, Text, TextCursor};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/text_range_initial_skip.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn offset(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn cursor<'a>(text: &'a Text, row: &Value) -> TextCursor<'a> {
    text.cursor_range(offset(&row["from"]), offset(&row["to"]))
        .unwrap()
}

fn state(cursor: &TextCursor<'_>) -> Value {
    json!([cursor.value(), cursor.line_break(), cursor.done()])
}

fn assert_steps(direction: &str) {
    for row in rows().filter(|row| row["id"].as_str().unwrap().starts_with(direction)) {
        let Some(steps) = row["steps"].as_array() else {
            continue;
        };
        let id = row["id"].as_str().unwrap();
        let text = Text::new(row["source"].as_str().unwrap());
        let mut cursor = cursor(&text, &row);
        assert_eq!(state(&cursor), row["initial"], "{id}");
        for (index, step) in steps.iter().enumerate() {
            let skip = isize::try_from(step[0].as_i64().unwrap()).unwrap();
            let chunk = if skip == 0 && index % 2 == 0 {
                cursor.next()
            } else {
                cursor.next_with_skip(skip).unwrap()
            };
            assert_eq!(
                chunk,
                (step[3] == false).then(|| step[1].as_str().unwrap()),
                "{id} step {index}"
            );
            assert_eq!(
                state(&cursor),
                json!([step[1], step[2], step[3]]),
                "{id} step {index}"
            );
        }
    }
}

#[test]
fn forward_initial_signed_skip_matches_the_pin() {
    assert_steps("forward-");
}

#[test]
fn reverse_initial_signed_skip_matches_the_pin() {
    assert_steps("reverse-");
}

#[test]
fn initial_skip_rejects_scalar_splits_without_advancing() {
    for row in rows().filter(|row| row["unsupported"] == "surrogate") {
        let text = Text::new(row["source"].as_str().unwrap());
        let mut cursor = cursor(&text, &row);
        let forward = row["id"] == "forward-negative-splits-scalar";
        // The reverse skip ends inside the same scalar in the native API. It
        // cannot be a projection of the upstream target, which has no byte offset.
        let (skip, units, retry_skip, chunk) = if forward {
            (isize::MIN, json!([0xdca1, 98]), 4, "b")
        } else {
            (-2, json!([68, 0xd83d]), -5, "D💡")
        };
        assert_eq!(row["result"], json!([units, false, false]));
        assert_eq!(cursor.next_with_skip(skip), Err(EditError::InvalidRange));
        assert_eq!(state(&cursor), json!(["", false, false]));
        assert_eq!(cursor.next_with_skip(retry_skip), Ok(Some(chunk)));
    }
}

#[test]
fn initial_skips_keep_native_bounds_inside_crlf() {
    // The position between CR and LF has no `iterRange` counterpart.
    let text = Text::new("ab\r\ncd");
    let mut forward = text.cursor_range(3, 6).unwrap();
    assert_eq!(forward.next_with_skip(-1), Ok(Some("\n")));
    assert!(forward.line_break());
    let mut reverse = text.cursor_range(3, 0).unwrap();
    assert_eq!(reverse.next_with_skip(1), Ok(Some("ab")));
    assert!(!reverse.line_break());
}

#[test]
fn reverse_initial_skip_beyond_eof_keeps_native_clamping() {
    let row = rows()
        .find(|row| row["unsupported"] == "beyond-eof")
        .unwrap();
    let source = row["source"].as_str().unwrap();
    let text = Text::new(source);
    assert!(offset(&row["upstreamTarget"]) > text.len());
    assert_eq!(row["result"], json!([source, false, false]));
    let mut cursor = cursor(&text, &row);
    assert_eq!(cursor.next_with_skip(isize::MIN), Ok(Some("bcd")));
    assert_eq!(cursor.next(), None);
}
