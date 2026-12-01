use std::num::NonZeroUsize;

use codemirror_language::{IndentOptions, StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/cypher_utf16_indent.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn settings(case: &Value) -> StreamSettings {
    StreamSettings {
        tab_size: NonZeroUsize::new(case["tabSize"].as_u64().unwrap() as usize).unwrap(),
        indent_unit: case["unit"].as_u64().unwrap() as usize,
    }
}

fn indents(doc: &StreamDocument<'_, LegacyMode>, case: &Value) -> Value {
    let override_column = case["override"].as_u64().map(|column| column as usize);
    let override_line = |_| override_column;
    let options = IndentOptions {
        override_indentation: override_column
            .map(|_| &override_line as &dyn Fn(usize) -> Option<usize>),
        ..IndentOptions::default()
    };
    let source = doc.text().as_str();
    let offsets = std::iter::once(0).chain(source.match_indices(['\r', '\n']).filter_map(
        |(offset, ch)| {
            let after = offset + 1;
            (ch != "\r" || !source[after..].starts_with('\n')).then_some(after)
        },
    ));
    json!(
        offsets
            .map(|pos| json!([pos, doc.indentation(pos, options).unwrap()]))
            .collect::<Vec<_>>()
    )
}

#[test]
fn matches_pinned_cypher_indent_columns() {
    let language = LegacyMode::Cypher.language();
    let mismatches: Vec<_> = cases()
        .filter_map(|case| {
            let doc = language
                .parse(Text::new(case["source"].as_str().unwrap()), settings(&case))
                .unwrap();
            let actual = indents(&doc, &case);
            (actual != case["indents"])
                .then(|| format!("{}: expected {}, got {actual}", case["id"], case["indents"]))
        })
        .collect();
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn edit_and_repair_update_aligned_cypher_indents() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let supplementary = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let source = bmp["source"].as_str().unwrap();
    let language = LegacyMode::Cypher.language();
    let mut doc = language.parse(Text::new(source), settings(&bmp)).unwrap();
    assert_eq!(indents(&doc, &bmp), bmp["indents"]);

    let from = source.find('β').unwrap();
    for (old, new, expected) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
        let change = Change::new(from..from + old.len_utf8(), new.to_string());
        doc.apply_changes(&ChangeSet::single(change).unwrap())
            .unwrap();
        assert_eq!(doc.text().as_str(), expected["source"].as_str().unwrap());
        assert_eq!(
            indents(&doc, expected),
            expected["indents"],
            "{}",
            expected["id"]
        );
    }
}
