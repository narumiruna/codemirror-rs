use codemirror_state::utf16::Text;
use serde_json::{Value, json};

#[test]
fn lossless_line_cursor_matches_pinned_empty_lines_and_signed_skips() {
    for row in include_str!("fixtures/utf16_line_cursor.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let range: Option<[usize; 2]> = serde_json::from_value(row["range"].clone()).unwrap();
        let mut cursor = match range {
            None => text.cursor_lines(),
            Some([from, to]) => text.cursor_line_range(from, to).unwrap(),
        };
        assert!(!cursor.done(), "{name}");
        assert!(cursor.value().is_empty(), "{name}");
        let skips: Vec<isize> = serde_json::from_value(row["skips"].clone()).unwrap();
        for (index, skip) in skips.into_iter().enumerate() {
            let item = cursor.next_with_skip(skip);
            assert_eq!(
                json!([cursor.value().to_units(), cursor.done(), false]),
                row["steps"][index],
                "{name} step {index}"
            );
            assert_eq!(item.as_ref(), (!cursor.done()).then(|| cursor.value()));
        }
    }
}

#[test]
fn logical_line_cursor_preserves_content_and_rejects_invalid_bounds() {
    let text = Text::from_lines(&[&[10], &[], &[13, 0xd800]]).unwrap();
    let lines: Vec<_> = text.cursor_lines().map(|line| line.to_units()).collect();
    assert_eq!(lines, [vec![10], Vec::new(), vec![13, 0xd800]]);
    assert!(text.cursor_line_range(0, 4).is_none());
    assert!(text.cursor_line_range(4, 4).is_none());
    assert!(text.cursor_line_range(1, 5).is_none());
}
