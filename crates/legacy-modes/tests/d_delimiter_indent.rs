//! Indentation from the D export in `@codemirror/legacy-modes` 6.5.5.
//! See `fixtures/d_delimiter_indent.mjs` for the offline Chromium replay.

use std::num::NonZeroUsize;

use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/d_delimiter_indent.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn settings(case: &Value) -> StreamSettings {
    StreamSettings {
        tab_size: NonZeroUsize::new(case["tabSize"].as_u64().unwrap() as usize).unwrap(),
        indent_unit: case["unit"].as_u64().unwrap() as usize,
    }
}

fn indentation(doc: &StreamDocument<'_, LegacyMode>) -> Value {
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
fn matches_pinned_d_delimiter_indentation() {
    let language = LegacyMode::D.language();
    let mismatches: Vec<_> = cases()
        .filter_map(|case| {
            let source = case["source"].as_str().unwrap();
            let doc = language.parse(Text::new(source), settings(&case)).unwrap();
            let actual = indentation(&doc);
            (actual != case["indents"])
                .then(|| format!("{}: expected {}, got {actual}", case["id"], case["indents"]))
        })
        .collect();
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn replacing_a_d_string_scalar_updates_nested_indentation() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let supplementary = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let source = bmp["source"].as_str().unwrap();
    let language = LegacyMode::D.language();
    let mut doc = language.parse(Text::new(source), settings(&bmp)).unwrap();
    assert_eq!(indentation(&doc), bmp["indents"]);

    let start = source.find('β').unwrap();
    for (old, new, expected) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
        let change = Change::new(start..start + old.len_utf8(), new.to_string());
        doc.apply_changes(&ChangeSet::single(change).unwrap())
            .unwrap();
        assert_eq!(doc.text().as_str(), expected["source"].as_str().unwrap());
        assert_eq!(indentation(&doc), expected["indents"], "{}", expected["id"]);
    }
}
