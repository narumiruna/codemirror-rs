//! Erlang indentation anchors from `@codemirror/legacy-modes` 6.5.5.
//! See `fixtures/erlang_anchor_columns.mjs` for the offline replay.

use std::num::NonZeroUsize;

use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/erlang_anchor_columns.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn mode() -> LegacyMode {
    LegacyMode::from_export("@codemirror/legacy-modes/mode/erlang", "erlang").unwrap()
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
    let rows: Vec<_> = (1..=text.line_count())
        .map(|number| {
            let start = text.line(number).unwrap().range.start;
            json!([start, doc.indentation(start, Default::default()).unwrap()])
        })
        .collect();
    json!(rows)
}

#[test]
fn matches_pinned_erlang_indentation() {
    let language = mode().language();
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
fn matches_pinned_erlang_raw_styles_and_byte_ranges() {
    let mode = mode();
    for case in cases() {
        let source = source(&case);
        let settings = settings(&case);
        let actual: Vec<_> = Tokenizer::new(&mode, source, settings.tab_size, settings.indent_unit)
            .map(|token| {
                let token = token.unwrap();
                assert_eq!(token.text, &source[token.range.clone()]);
                json!([token.range.start, token.range.end, token.style])
            })
            .collect();
        assert_eq!(json!(actual), case["tokens"], "{}", case["id"]);
    }
}

#[test]
fn retained_erlang_document_recomputes_anchors_after_edit_and_revert() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let supplementary = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let language = mode().language();
    let settings = settings(&bmp);
    let mut doc = language.parse(Text::new(source(&bmp)), settings).unwrap();
    let from = source(&bmp).find('β').unwrap();
    assert_eq!(indents(&doc), bmp["indents"]);
    for (old, new, case) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
        let change = Change::new(from..from + old.len_utf8(), new.to_string());
        doc.apply_changes(&ChangeSet::single(change).unwrap())
            .unwrap();
        assert_eq!(doc.text().as_str(), source(case));
        assert_eq!(indents(&doc), case["indents"], "{}", case["id"]);

        let cold = language.parse(Text::new(source(case)), settings).unwrap();
        let range = 0..doc.text().len();
        assert!(
            doc.tokens(range.clone())
                .unwrap()
                .eq(cold.tokens(range).unwrap()),
            "{}",
            case["id"]
        );
    }
}
