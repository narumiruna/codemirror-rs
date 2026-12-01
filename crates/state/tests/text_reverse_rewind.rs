//! Reverse range rewinds from @codemirror/state 6.7.6 in native bytes.

use codemirror_state::{EditError, Text};
use serde_json::{Value, json};

#[test]
fn a_rewind_can_read_past_the_upper_bound() {
    replay("cross-upper");
}

#[test]
fn rewind_distance_is_capped_by_the_lower_bound() {
    replay("cap-at-lower-distance");
}

#[test]
fn a_rewind_within_the_cap_and_the_lower_terminal_bound_still_work() {
    replay("within-cap");
}

#[test]
fn a_rewind_keeps_utf8_and_crlf_coordinates() {
    replay("cross-upper-utf8-crlf");

    let text = Text::new("éabcde\r\n\r\n𐐀z\r\ntail");
    let mut cursor = text.cursor_range(9, 0).unwrap();
    assert_eq!(cursor.next(), Some("\r\n"));
    assert_eq!(cursor.next_with_skip(-5), Err(EditError::InvalidRange));
    assert_eq!(cursor.value(), "\r\n");
    assert!(cursor.line_break());
    assert!(!cursor.done());
    assert_eq!(cursor.next_with_skip(-4), Ok(Some("\r\n")));
    assert_eq!(cursor.next(), Some("\r\n"));
}

#[test]
fn native_clamps_still_apply_to_partial_crlf_bounds_and_past_eof() {
    let text = Text::new("d\r\nabcd\r\n\r\nxyz");
    for (upper, lower, ending) in [(8, 0, "\r"), (9, 2, "\r\n")] {
        let mut cursor = text.cursor_range(upper, lower).unwrap();
        assert_eq!(cursor.next(), Some(ending));
        assert_eq!(cursor.next_with_skip(-4), Ok(Some(ending)));
        assert!(cursor.line_break());
        assert_eq!(cursor.next(), Some("abcd"));
    }

    let text = Text::new("abcd\nx");
    let mut cursor = text.cursor_range(5, 0).unwrap();
    assert_eq!(cursor.next(), Some("\n"));
    assert_eq!(cursor.next_with_skip(isize::MIN), Ok(Some("\n")));
    assert_eq!(cursor.next(), Some("abcd"));
    assert_eq!(cursor.next_with_skip(-1), Ok(None));
    assert!(cursor.done());
}

fn replay(id: &str) {
    let row = include_str!("fixtures/text_reverse_rewind.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["id"] == id)
        .expect("pinned cursor scenario");
    let text = Text::new(row["source"].as_str().unwrap());
    let offset = |key: &str| usize::try_from(row[key].as_u64().unwrap()).unwrap();
    let mut cursor = text.cursor_range(offset("from"), offset("to")).unwrap();
    for (index, step) in row["steps"].as_array().unwrap().iter().enumerate() {
        let skip = isize::try_from(step[0].as_i64().unwrap()).unwrap();
        let chunk = if skip == 0 && index % 2 == 0 {
            cursor.next()
        } else {
            cursor.next_with_skip(skip).unwrap()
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
