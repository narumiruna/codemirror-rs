//! Cursor records captured from @codemirror/state 6.7.6.

use codemirror_state::utf16::{Direction, Text, TextCursor};
use serde_json::{Value, from_value};

type Record = (Vec<u16>, bool, bool);
type Step = (isize, Vec<u16>, bool, bool);

fn record(cursor: &TextCursor<'_>) -> Record {
    (
        cursor.value().to_units(),
        cursor.line_break(),
        cursor.done(),
    )
}

#[test]
fn unit_cursor_matches_pinned_chunk_break_and_done_records() {
    for row in include_str!("fixtures/utf16_text_cursor.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let recipe: Vec<(usize, Vec<u16>)> = from_value(row["recipe"].clone()).unwrap();
        let lines: Vec<_> = recipe
            .into_iter()
            .map(|(count, tail)| {
                let mut line = vec![u16::from(b'a'); count];
                line.extend(tail);
                line
            })
            .collect();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let mut cursor = match row["mode"].as_i64() {
            Some(1) => doc.cursor(Direction::Forward),
            Some(-1) => doc.cursor(Direction::Reverse),
            _ => {
                let [from, to]: [usize; 2] = from_value(row["mode"].clone()).unwrap();
                doc.cursor_range(from, to).unwrap()
            }
        };
        let initial: Record = from_value(row["initial"].clone()).unwrap();
        assert_eq!(record(&cursor), initial, "{name} initial");
        let steps: Vec<Step> = from_value(row["steps"].clone()).unwrap();
        for (index, (skip, units, line_break, done)) in steps.into_iter().enumerate() {
            let chunk = if skip == 0 {
                cursor.next()
            } else {
                cursor.next_with_skip(skip)
            };
            let step = format!("{name}, step {index}, skip {skip}");
            assert_eq!(chunk.as_ref(), (!done).then(|| cursor.value()), "{step}");
            assert_eq!(record(&cursor), (units, line_break, done), "{step}");
            if let Some(chunk) = chunk {
                // A stored break keeps its metadata when returned as Text.
                assert_eq!(chunk.line_count(), 1 + usize::from(line_break), "{step}");
            }
        }
    }
}

#[test]
fn signed_cursor_range_matches_pinned_steps_outside_document_bounds() {
    let mut rows = include_str!("fixtures/utf16_text_range_signed.jsonl").lines();
    let pin: Value = serde_json::from_str(rows.next().unwrap()).unwrap();
    assert_eq!(pin["name"], "@codemirror/state");
    assert_eq!(pin["version"], "6.7.6");
    assert_eq!(
        pin["integrity"],
        "sha512-kAz+AncRtKuIknedxT1bq4XwXv4UowhbkHU1myPrtVb/jZtImWuV5BXzv5vK6i3kYACsdiZiQKFQQ5Mq7elW8w=="
    );
    for row in rows {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let from = from_value(row["from"].clone()).unwrap();
        let to = from_value(row["to"].clone()).unwrap();
        let mut cursor = doc.cursor_range_signed(from, to);
        let initial: Record = from_value(row["initial"].clone()).unwrap();
        assert_eq!(record(&cursor), initial, "{name} initial");
        let steps: Vec<Step> = from_value(row["steps"].clone()).unwrap();
        for (index, (skip, units, line_break, done)) in steps.into_iter().enumerate() {
            let chunk = cursor.next_with_skip(skip);
            let step = format!("{name}, step {index}, skip {skip}");
            assert_eq!(record(&cursor), (units, line_break, done), "{step}");
            assert_eq!(chunk.as_ref(), (!done).then(|| cursor.value()), "{step}");
        }
    }
}

#[test]
fn unit_cursor_rejects_only_out_of_bounds_range_offsets() {
    let doc = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    assert!(doc.cursor_range(0, doc.len()).is_some());
    assert!(doc.cursor_range(1, 1).is_some());
    assert!(doc.cursor_range(doc.len() + 1, 0).is_none());
    assert!(doc.cursor_range(0, doc.len() + 1).is_none());
    assert!(doc.cursor_range(usize::MAX, usize::MAX).is_none());
}

#[test]
fn signed_cursor_range_accepts_extreme_endpoints_and_skips() {
    let doc = Text::from_lines(&[&[0xd800], &[], &[0xdfff]]).unwrap();
    let mut cursor = doc.cursor_range_signed(isize::MAX, isize::MIN);
    assert_eq!(cursor.next_with_skip(isize::MAX), None);
    assert!(cursor.done());
    let chunk = cursor.next_with_skip(isize::MIN).unwrap();
    assert_eq!(chunk.to_units(), [0xdfff]);
    assert!(!cursor.done());
    assert!(!cursor.line_break());
}

#[test]
fn whole_document_cursor_accepts_extreme_signed_skips() {
    let doc = Text::from_lines(&[&[0xd800], &[], &[0xdfff]]).unwrap();
    for (direction, first) in [(Direction::Forward, 0xd800), (Direction::Reverse, 0xdfff)] {
        let mut cursor = doc.cursor(direction);
        assert_eq!(cursor.next_with_skip(isize::MAX), None);
        assert!(cursor.done());
        let chunk = cursor.next_with_skip(isize::MIN).unwrap();
        assert_eq!(chunk.to_units(), [first]);
        assert!(!cursor.done());
        assert!(!cursor.line_break());
    }
}
