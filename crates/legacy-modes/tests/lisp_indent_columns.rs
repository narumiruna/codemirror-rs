use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lisp_indent_columns.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn modes() -> [(&'static str, LegacyMode); 2] {
    [
        ("commonlisp", LegacyMode::CommonLisp),
        ("clojure", LegacyMode::Clojure),
    ]
}

fn indents(doc: &StreamDocument<'_, LegacyMode>) -> Value {
    let source = doc.text().as_str();
    json!(
        std::iter::once(0)
            .chain(source.match_indices('\n').map(|(i, _)| i + 1))
            .map(|pos| json!([pos, doc.indentation(pos, Default::default()).unwrap()]))
            .collect::<Vec<_>>()
    )
}

#[test]
fn matches_pinned_lisp_indentation_columns() {
    let mut mismatches = Vec::new();
    for (name, mode) in modes() {
        let language = mode.language();
        for case in cases().filter(|case| case["mode"] == name) {
            let doc = language
                .parse(
                    Text::new(case["source"].as_str().unwrap()),
                    StreamSettings::default(),
                )
                .unwrap();
            let actual = indents(&doc);
            let expected = &case["indents"];
            if actual != *expected {
                mismatches.push(format!(
                    "{name} {}: expected {expected}, got {actual}",
                    case["id"]
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn editing_a_lisp_head_updates_first_argument_alignment() {
    for (name, mode) in modes() {
        let case = |id| {
            cases()
                .find(|case| case["mode"] == name && case["id"] == id)
                .unwrap()
        };
        let bmp = case("edit-bmp");
        let supplementary = case("edit-supplementary");
        let source = bmp["source"].as_str().unwrap();
        let at = source.find('β').unwrap();
        let language = mode.language();
        let mut doc = language
            .parse(Text::new(source), StreamSettings::default())
            .unwrap();
        assert_eq!(indents(&doc), bmp["indents"], "{name}: before edit");
        for (from, to, expected) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
            let changes =
                ChangeSet::single(Change::new(at..at + from.len_utf8(), to.to_string())).unwrap();
            doc.apply_changes(&changes).unwrap();
            assert_eq!(doc.text().as_str(), expected["source"].as_str().unwrap());
            assert_eq!(indents(&doc), expected["indents"], "{name}: after edit");
        }
    }
}
