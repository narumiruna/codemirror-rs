use std::num::NonZeroUsize;

use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/go_delimiter_indent.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn settings(case: &Value) -> StreamSettings {
    StreamSettings {
        tab_size: NonZeroUsize::new(case["tabSize"].as_u64().unwrap() as usize).unwrap(),
        indent_unit: case["unit"].as_u64().unwrap() as usize,
    }
}

fn indentations(doc: &StreamDocument<'_, LegacyMode>) -> Value {
    let source = doc.text().as_str();
    let indents: Vec<_> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(i, _)| i + 1))
        .map(|pos| json!([pos, doc.indentation(pos, Default::default()).unwrap()]))
        .collect();
    json!(indents)
}

#[test]
fn matches_pinned_legacy_go_delimiter_indentation() {
    let language = LegacyMode::Go.language();
    let mismatches: Vec<_> = cases()
        .filter_map(|case| {
            let doc = language
                .parse(Text::new(case["source"].as_str().unwrap()), settings(&case))
                .unwrap();
            let actual = indentations(&doc);
            (actual != case["indents"])
                .then(|| format!("{}: expected {}, got {actual}", case["id"], case["indents"]))
        })
        .collect();
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn replacing_a_go_string_scalar_updates_nested_indentation() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let supplementary = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let source = bmp["source"].as_str().unwrap();
    let language = LegacyMode::Go.language();
    let mut doc = language.parse(Text::new(source), settings(&bmp)).unwrap();
    assert_eq!(indentations(&doc), bmp["indents"]);

    let from = source.find('β').unwrap();
    for (old, new, expected) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
        let change = Change::new(from..from + old.len_utf8(), new.to_string());
        doc.apply_changes(&ChangeSet::single(change).unwrap())
            .unwrap();
        assert_eq!(doc.text().as_str(), expected["source"].as_str().unwrap());
        assert_eq!(
            indentations(&doc),
            expected["indents"],
            "{}",
            expected["id"]
        );
    }
}
