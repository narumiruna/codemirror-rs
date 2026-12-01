//! Aligned FCL blocks use UTF-16 columns with tab stops. See
//! `fixtures/fcl_indent_columns.md` for the pinned Chromium replay.

use std::num::NonZeroUsize;

use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/fcl_indent_columns.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn source(case: &Value) -> &str {
    case["source"].as_str().unwrap()
}

fn settings(case: &Value) -> StreamSettings {
    StreamSettings {
        tab_size: NonZeroUsize::new(case["tabSize"].as_u64().unwrap() as usize).unwrap(),
        indent_unit: case["unit"].as_u64().unwrap() as usize,
    }
}

fn indents(doc: &StreamDocument<'_, LegacyMode>) -> Value {
    let text = doc.text();
    let indents: Vec<_> = (1..=text.line_count())
        .map(|number| {
            let start = text.line(number).unwrap().range.start;
            doc.indentation(start, Default::default()).unwrap()
        })
        .collect();
    json!(indents)
}

#[test]
fn matches_pinned_fcl_indent_columns() {
    let language = LegacyMode::Fcl.language();
    let mismatches: Vec<_> = cases()
        .filter_map(|case| {
            let doc = language
                .parse(Text::new(source(&case)), settings(&case))
                .unwrap();
            let actual = indents(&doc);
            (actual != case["indents"])
                .then(|| format!("{}: expected {}, got {actual}", case["id"], case["indents"]))
        })
        .collect();
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn editing_an_fcl_block_prefix_updates_its_aligned_indent() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let supplementary = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let language = LegacyMode::Fcl.language();
    let mut doc = language
        .parse(Text::new(source(&bmp)), settings(&bmp))
        .unwrap();
    assert_eq!(indents(&doc), bmp["indents"]);

    let start = source(&bmp).find('β').unwrap();
    for (old, new, expected) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
        let change = Change::new(start..start + old.len_utf8(), new.to_string());
        doc.apply_changes(&ChangeSet::single(change).unwrap())
            .unwrap();
        assert_eq!(doc.text().as_str(), source(expected));
        assert_eq!(indents(&doc), expected["indents"], "{}", expected["id"]);
    }
}
