//! Pinned legacy stream columns: see `fixtures/token_start_columns.mjs`.

use std::num::NonZeroUsize;

use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/token_start_columns.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn mode(case: &Value) -> LegacyMode {
    let path = format!(
        "@codemirror/legacy-modes/mode/{}",
        case["module"].as_str().unwrap()
    );
    LegacyMode::from_export(&path, case["mode"].as_str().unwrap()).unwrap()
}

fn source(snapshot: &Value) -> &str {
    snapshot["source"].as_str().unwrap()
}

fn settings(case: &Value) -> StreamSettings {
    StreamSettings {
        tab_size: NonZeroUsize::new(case["tabSize"].as_u64().unwrap() as usize).unwrap(),
        indent_unit: case["unit"].as_u64().unwrap() as usize,
    }
}

fn indents(doc: &StreamDocument<'_, LegacyMode>) -> Value {
    let text = doc.text();
    let rows: Vec<_> = (1..=text.line_count())
        .map(|line| {
            let start = text.line(line).unwrap().range.start;
            json!([start, doc.indentation(start, Default::default()).unwrap()])
        })
        .collect();
    json!(rows)
}

#[test]
fn matches_pinned_token_styles_and_byte_ranges() {
    for case in cases() {
        let mode = mode(&case);
        let settings = settings(&case);
        let before = &case["before"];
        let after = case["edit"].get("after");
        for snapshot in std::iter::once(before).chain(after) {
            let source = source(snapshot);
            let tokens: Vec<_> =
                Tokenizer::new(&mode, source, settings.tab_size, settings.indent_unit)
                    .map(|token| {
                        let token = token.unwrap();
                        assert_eq!(token.text, &source[token.range.clone()]);
                        json!([token.range.start, token.range.end, token.style])
                    })
                    .collect();
            assert_eq!(
                json!(tokens),
                snapshot["tokens"],
                "{mode:?} {}: {source:?}",
                case["id"]
            );
        }
    }
}

#[test]
fn matches_pinned_indentation_through_edits_and_reverts() {
    for case in cases() {
        let mode = mode(&case);
        let language = mode.language();
        let settings = settings(&case);
        let before = &case["before"];
        let mut doc = language.parse(Text::new(source(before)), settings).unwrap();
        assert_eq!(
            indents(&doc),
            before["indents"],
            "{mode:?} {}: before edit",
            case["id"]
        );
        let edit = &case["edit"];
        if edit.is_null() {
            continue;
        }
        let from = edit["from"].as_u64().unwrap() as usize;
        let old = edit["old"].as_str().unwrap();
        let insert = edit["insert"].as_str().unwrap();
        for (old, new, expected) in [(old, insert, &edit["after"]), (insert, old, before)] {
            assert_eq!(&doc.text().as_str()[from..from + old.len()], old);
            let change = Change::new(from..from + old.len(), new);
            doc.apply_changes(&ChangeSet::single(change).unwrap())
                .unwrap();
            let source = source(expected);
            assert_eq!(doc.text().as_str(), source);
            assert_eq!(
                indents(&doc),
                expected["indents"],
                "{mode:?} {}: {source:?}",
                case["id"]
            );
            let fresh = language.parse(Text::new(source), settings).unwrap();
            let range = 0..source.len();
            assert!(
                doc.tokens(range.clone())
                    .unwrap()
                    .eq(fresh.tokens(range).unwrap()),
                "{mode:?} {}: retained highlights differ from fresh highlights",
                case["id"]
            );
        }
    }
}
