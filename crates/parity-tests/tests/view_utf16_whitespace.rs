use std::ops::Range;

use codemirror_rs::utf16::{
    Compartment, EditorSelection, EditorState, Extension, Text, TextInput, TransactionSpec,
    view::{
        Viewport,
        decorations::{DecorationKind, DecorationSet},
        highlight_trailing_whitespace, highlight_whitespace, whitespace_decorations,
    },
};
use serde_json::{Value, json};

fn state(text: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn stock() -> Extension {
    Extension::group([highlight_whitespace(), highlight_trailing_whitespace()])
}

fn fixture_text(source: &str) -> Text {
    // The capture uses logical LF or CRLF separators. Bare CR is content.
    let lines: Vec<Vec<u16>> = source
        .replace("\r\n", "\n")
        .split('\n')
        .map(|line| line.encode_utf16().collect())
        .collect();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn offset(source: &str, value: &Value) -> usize {
    let byte = value.as_u64().unwrap() as usize;
    source[..byte].replace("\r\n", "\n").encode_utf16().count()
}

fn bounds(source: &str, range: &Value) -> Range<usize> {
    offset(source, &range[0])..offset(source, &range[1])
}

fn pairs(set: &DecorationSet) -> Value {
    Value::Array(
        set.iter(0)
            .map(|mark| {
                let DecorationKind::Mark(class) = mark.value.kind() else {
                    panic!("invalid whitespace mark")
                };
                json!([mark.from, mark.to, class.class()])
            })
            .collect(),
    )
}

fn expected(source: &str, rows: &Value) -> Value {
    Value::Array(
        rows.as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let range = bounds(source, row);
                json!([range.start, range.end, row[2]])
            })
            .collect(),
    )
}

#[test]
fn browser_rows_use_exact_units_at_visible_ranges_and_hidden_gaps() {
    for line in include_str!("fixtures/view_highlights.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["text"].as_str().unwrap();
        let doc = fixture_text(source);
        let viewport = Viewport::new(
            &doc,
            bounds(source, &row["interval"]),
            row["visible"]
                .as_array()
                .unwrap()
                .iter()
                .map(|range| bounds(source, range)),
        )
        .unwrap();
        let projection = whitespace_decorations(&state(&doc, stock()), &viewport).unwrap();
        assert_eq!(
            pairs(&projection.spaces_and_tabs),
            expected(source, &row["whitespace"]),
            "{}",
            row["name"]
        );
        assert_eq!(
            pairs(&projection.trailing),
            expected(source, &row["trailing"]),
            "{}",
            row["name"]
        );
    }
}

#[test]
fn installed_marks_follow_browser_reconfiguration() {
    let slot = Compartment::new();
    let mut current = None;
    for line in include_str!("fixtures/view_highlight_extensions.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["kind"] != "config" {
            continue;
        }
        let source = row["doc"].as_str().unwrap();
        let doc = fixture_text(source);
        let before = current
            .take()
            .unwrap_or_else(|| state(&doc, slot.of(Extension::default())));
        let enabled = row["enabled"].as_array().unwrap();
        let extension = Extension::group(enabled.iter().flat_map(|index| {
            let ext = match index.as_u64().unwrap() {
                1 => highlight_whitespace(),
                2 => highlight_trailing_whitespace(),
                _ => Extension::default(),
            };
            [ext.clone(), ext]
        }));
        let after = before
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(extension)],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        let projection = whitespace_decorations(&after, &Viewport::complete(&doc)).unwrap();
        assert_eq!(
            pairs(&projection.spaces_and_tabs),
            expected(source, &row["sets"][1])
        );
        assert_eq!(
            pairs(&projection.trailing),
            expected(source, &row["sets"][2])
        );
        current = Some(after);
    }
}

#[test]
fn content_breaks_and_surrogates_are_distinct_from_stored_breaks() {
    let doc =
        Text::from_lines(&[&[0xd83d, 0xde00, 9, 0xdc00, 32, 13, 10], &[0x85, 0xfeff, 9]]).unwrap();
    let state = state(&doc, stock());
    let viewport = Viewport::new(&doc, 1..doc.len(), std::iter::once(1..doc.len())).unwrap();
    let projection = whitespace_decorations(&state, &viewport).unwrap();
    assert_eq!(
        pairs(&projection.spaces_and_tabs),
        json!([
            [2, 3, "cm-highlightTab"],
            [4, 5, "cm-highlightSpace"],
            [10, 11, "cm-highlightTab"]
        ])
    );
    assert_eq!(
        pairs(&projection.trailing),
        json!([[4, 7, "cm-trailingSpace"], [9, 11, "cm-trailingSpace"]])
    );
}
