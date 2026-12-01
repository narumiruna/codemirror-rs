use codemirror_language::StreamSettings;
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn scheme() -> LegacyMode {
    LegacyMode::from_export("@codemirror/legacy-modes/mode/scheme", "scheme").unwrap()
}

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/scheme_head_indent.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn matches_pinned_scheme_head_indentation() {
    let language = scheme().language();
    for case in cases() {
        let source = case["source"].as_str().unwrap();
        let doc = language
            .parse(Text::new(source), StreamSettings::default())
            .unwrap();
        let indents: Vec<_> = std::iter::once(0)
            .chain(source.match_indices('\n').map(|(i, _)| i + 1))
            .map(|pos| json!([pos, doc.indentation(pos, Default::default()).unwrap()]))
            .collect();
        assert_eq!(json!(indents), case["indents"], "{}", case["id"]);
    }
}

#[test]
fn replacing_a_scheme_head_updates_following_line_indentation() {
    let before = cases().find(|case| case["id"] == "bmp-head").unwrap();
    let after = cases()
        .find(|case| case["id"] == "supplementary-head")
        .unwrap();
    let source = before["source"].as_str().unwrap();
    let mut doc = scheme()
        .language()
        .parse(Text::new(source), StreamSettings::default())
        .unwrap();
    let indent = |doc: &codemirror_language::StreamDocument<'_, LegacyMode>| {
        let pos = doc.text().as_str().find('\n').unwrap() + 1;
        json!([pos, doc.indentation(pos, Default::default()).unwrap()])
    };
    assert_eq!(indent(&doc), before["indents"][1]);
    doc.apply_changes(&ChangeSet::single(Change::new(1..1 + 'β'.len_utf8(), "🧪")).unwrap())
        .unwrap();
    assert_eq!(doc.text().as_str(), after["source"].as_str().unwrap());
    assert_eq!(indent(&doc), after["indents"][1]);
}
