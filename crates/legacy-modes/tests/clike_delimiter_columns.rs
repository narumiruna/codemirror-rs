//! Pinned CodeMirror C-like replay: see `fixtures/clike_delimiter_columns.mjs`.

use std::num::NonZeroUsize;

use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_legacy_modes::legacy_modes::{LegacyClike, LegacyClikeConfig, clike};
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::{StreamParser, Tokenizer};
use serde_json::{Value, json};

const MODULE: &str = "@codemirror/legacy-modes/mode/clike";

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/clike_delimiter_columns.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn names(case: &Value) -> impl Iterator<Item = &str> {
    case["modes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
}

enum Parser {
    Stock(LegacyMode),
    Factory(LegacyClike),
}

fn parser(name: &str) -> Parser {
    match name {
        "default" => Parser::Factory(clike(LegacyClikeConfig::default())),
        "unalignedCalls" => Parser::Factory(clike(LegacyClikeConfig {
            dont_align_calls: true,
            statement_indent_unit: 3,
            ..LegacyClikeConfig::default()
        })),
        _ => Parser::Stock(LegacyMode::from_export(MODULE, name).unwrap()),
    }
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

fn tokens(parser: &impl StreamParser, case: &Value) -> Value {
    let settings = settings(case);
    let rows = Tokenizer::new(
        parser,
        source(case),
        settings.tab_size,
        settings.indent_unit,
    )
    .map(|token| {
        let token = token.unwrap();
        json!([token.range.start, token.range.end, token.style])
    })
    .collect::<Vec<_>>();
    json!(rows)
}

fn indents<M: StreamParser>(doc: &StreamDocument<'_, M>) -> Value {
    let rows = std::iter::once(0)
        .chain(doc.text().as_str().match_indices('\n').map(|(i, _)| i + 1))
        .map(|pos| json!([pos, doc.indentation(pos, Default::default()).unwrap()]))
        .collect::<Vec<_>>();
    json!(rows)
}

#[test]
fn preserves_pinned_raw_token_styles_and_byte_ranges() {
    for case in cases() {
        for name in names(&case) {
            let actual = match parser(name) {
                Parser::Stock(mode) => tokens(&mode, &case),
                Parser::Factory(factory) => tokens(&factory, &case),
            };
            assert_eq!(actual, case["tokens"], "{name}: {}", case["id"]);
        }
    }
}

#[test]
fn aligns_c_like_delimiters_at_pinned_utf16_columns() {
    for case in cases() {
        let text = Text::new(source(&case));
        let settings = settings(&case);
        for name in names(&case) {
            let actual = match parser(name) {
                Parser::Stock(mode) => {
                    indents(&mode.language().parse(text.clone(), settings).unwrap())
                }
                Parser::Factory(factory) => {
                    indents(&factory.language().parse(text.clone(), settings).unwrap())
                }
            };
            assert_eq!(actual, case["indents"], "{name}: {}", case["id"]);
        }
    }
}

#[test]
fn recomputes_c_like_delimiter_indentation_after_edit_and_repair() {
    fn verify<M: StreamParser>(
        mut doc: StreamDocument<'_, M>,
        name: &str,
        bmp: &Value,
        supplementary: &Value,
    ) {
        let from = source(bmp).find('β').unwrap();
        assert_eq!(indents(&doc), bmp["indents"], "{name}: before edit");
        for (old, new, expected) in [('β', '🧪', supplementary), ('🧪', 'β', bmp)] {
            let change = Change::new(from..from + old.len_utf8(), new.to_string());
            doc.apply_changes(&ChangeSet::single(change).unwrap())
                .unwrap();
            assert_eq!(doc.text().as_str(), source(expected));
            assert_eq!(
                indents(&doc),
                expected["indents"],
                "{name}: {}",
                expected["id"]
            );
        }
    }

    for bmp in cases().filter(|case| case["id"] == "edit-bmp") {
        for name in names(&bmp) {
            let supplementary = cases()
                .find(|case| case["id"] == "edit-supplementary" && names(case).any(|n| n == name))
                .unwrap();
            let text = Text::new(source(&bmp));
            let settings = settings(&bmp);
            match parser(name) {
                Parser::Stock(mode) => verify(
                    mode.language().parse(text, settings).unwrap(),
                    name,
                    &bmp,
                    &supplementary,
                ),
                Parser::Factory(factory) => verify(
                    factory.language().parse(text, settings).unwrap(),
                    name,
                    &bmp,
                    &supplementary,
                ),
            }
        }
    }
}
