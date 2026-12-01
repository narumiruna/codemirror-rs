//! Reverse text cursor steps compared with @codemirror/state 6.7.6.

use codemirror_state::Text;
use serde_json::{Value, json};

#[test]
fn positive_skip_after_suffix_at_upper_bound_keeps_the_line_break() {
    replay("suffix-lands-at-upper-bound");
}

#[test]
fn positive_skip_after_rewind_at_upper_bound_keeps_the_full_line() {
    replay("rewind-lands-at-upper-bound");
}

#[test]
fn positive_skip_at_upper_bound_preserves_crlf_and_utf8_boundaries() {
    replay("unicode-crlf-upper-bound");
}

#[test]
fn reverse_skips_below_the_bound_and_zero_steps_still_work() {
    replay("skip-below-upper-bound");
    replay("zero-skip-at-upper-bound");
}

fn replay(id: &str) {
    let row = include_str!("fixtures/text_reverse_skip_at_upper_bound.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["id"] == id)
        .expect("pinned cursor scenario");
    let text = Text::new(row["source"].as_str().unwrap());
    let upper = usize::try_from(row["from"].as_u64().unwrap()).unwrap();
    let mut cursor = text.cursor_range(upper, 0).unwrap();
    for (index, step) in row["steps"].as_array().unwrap().iter().enumerate() {
        let skip = isize::try_from(step[0].as_i64().unwrap()).unwrap();
        let chunk = if skip == 0 {
            cursor.next()
        } else {
            cursor
                .next_with_skip(skip)
                .unwrap_or_else(|error| panic!("{id} step {index}: {error:?}"))
        };
        assert_eq!(
            json!([skip, cursor.value(), cursor.done(), cursor.line_break()]),
            *step,
            "{id} step {index}"
        );
        assert_eq!(
            chunk,
            (!cursor.done()).then(|| cursor.value()),
            "{id} step {index}"
        );
    }
}
