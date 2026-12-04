use codemirror_state::{EditError, utf16::Text};
use serde_json::Value;

fn text(value: &Value) -> Text {
    Text::from_json(value.as_str().unwrap()).unwrap()
}

#[test]
fn signed_clipping_preserves_stored_breaks_like_pinned_text() {
    for line in include_str!("fixtures/utf16_text_clip.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = text(&row["source"]);
        let insert = text(&row["insert"]);
        let before = source.clone();
        for case in row["cases"].as_array().unwrap() {
            let at = |key: &str| isize::try_from(case[key].as_i64().unwrap()).unwrap();
            let range = at("from")..at("to");
            assert_eq!(
                source.slice_clipped(range.clone()),
                text(&case["slice"]),
                "slice {range:?}"
            );
            assert_eq!(
                source.replace_clipped(range.clone(), &insert).unwrap(),
                text(&case["replace"]),
                "replace {range:?}"
            );
            assert_eq!(
                source
                    .replace_clipped(range.clone(), &Text::default())
                    .unwrap(),
                text(&case["delete"]),
                "delete {range:?}"
            );
            assert_eq!(source, before);
        }
    }
}

#[test]
fn checked_edits_still_reject_invalid_ranges() {
    let source = Text::from_lines(&[&[0xd800, 0xdc00]]).unwrap();
    let insert = Text::from_lines(&[&[0xd800]]).unwrap();
    assert_eq!(source.slice(0..3), Err(EditError::InvalidRange));
    assert_eq!(source.replace(0..3, &insert), Err(EditError::InvalidRange));
    assert_eq!(source.slice_clipped(isize::MIN..isize::MAX), source);
    assert_eq!(
        source
            .replace_clipped(isize::MIN..isize::MAX, &insert)
            .unwrap(),
        insert
    );
}
