//! Pinned Verilog, TL-Verilog, and VHDL replay. See `fixtures/legacy_hdl_utf16_columns.mjs`.

use std::num::NonZeroUsize;

use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/legacy_hdl_utf16_columns.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn mode(case: &Value) -> LegacyMode {
    let module = case["module"].as_str().unwrap();
    let name = case["name"].as_str().unwrap();
    LegacyMode::from_export(&format!("@codemirror/legacy-modes/mode/{module}"), name).unwrap()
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
    let rows: Vec<_> = std::iter::once(0)
        .chain(doc.text().as_str().match_indices('\n').map(|(i, _)| i + 1))
        .map(|pos| json!([pos, doc.indentation(pos, Default::default()).unwrap()]))
        .collect();
    json!(rows)
}

#[test]
fn hdl_raw_token_styles_and_byte_ranges_match_the_pin() {
    for case in cases() {
        let mode = mode(&case);
        let source = source(&case);
        let settings = settings(&case);
        let tokens: Vec<_> = Tokenizer::new(&mode, source, settings.tab_size, settings.indent_unit)
            .map(|token| {
                let token = token.unwrap();
                assert_eq!(token.text, &source[token.range.clone()]);
                json!([token.range.start, token.range.end, token.style])
            })
            .collect();
        assert_eq!(json!(tokens), case["tokens"], "{mode:?}: {}", case["id"]);
    }
}

#[test]
fn hdl_delimiter_indentation_matches_pinned_stream_language() {
    let diffs: Vec<_> = cases()
        .filter_map(|case| {
            let mode = mode(&case);
            let doc = mode
                .language()
                .parse(Text::new(source(&case)), settings(&case))
                .unwrap();
            let actual = indents(&doc);
            (actual != case["indents"]).then(|| {
                format!(
                    "{mode:?}/{}: expected {}, got {actual}",
                    case["id"], case["indents"]
                )
            })
        })
        .collect();
    assert!(diffs.is_empty(), "\n{}", diffs.join("\n"));
}

#[test]
fn hdl_delimiter_columns_follow_a_supplementary_edit_and_revert() {
    for bmp in cases().filter(|case| case["id"] == "edit-bmp") {
        let mode = mode(&bmp);
        let supplementary = cases()
            .find(|case| case["name"] == bmp["name"] && case["id"] == "edit-supplementary")
            .unwrap();
        let language = mode.language();
        let settings = settings(&bmp);
        let mut doc = language.parse(Text::new(source(&bmp)), settings).unwrap();
        assert_eq!(indents(&doc), bmp["indents"], "{mode:?}: before edit");
        let from = source(&bmp).find('β').unwrap();
        for (old, new, case) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
            let change = Change::new(from..from + old.len_utf8(), new.to_string());
            doc.apply_changes(&ChangeSet::single(change).unwrap())
                .unwrap();
            assert_eq!(doc.text().as_str(), source(case));
            assert_eq!(indents(&doc), case["indents"], "{mode:?}: {}", case["id"]);
            let cold = language.parse(Text::new(source(case)), settings).unwrap();
            let range = 0..doc.text().len();
            assert!(
                doc.tokens(range.clone())
                    .unwrap()
                    .eq(cold.tokens(range).unwrap()),
                "{mode:?}: {}",
                case["id"]
            );
        }
    }
}
