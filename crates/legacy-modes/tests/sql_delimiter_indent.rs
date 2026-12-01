//! Replay the pinned legacy SQL indentation columns and original string byte ranges.

use std::num::NonZeroUsize;

use codemirror_language::{StreamDocument, StreamLanguage, StreamSettings};
use codemirror_legacy_modes::{LegacyMode, legacy_modes::sql};
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::StreamParser;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/sql_delimiter_indent.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn usize_at(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn parse<'a, M: StreamParser>(
    language: &'a StreamLanguage<M>,
    case: &Value,
) -> StreamDocument<'a, M> {
    language
        .parse(
            Text::new(case["source"].as_str().unwrap()),
            StreamSettings {
                tab_size: NonZeroUsize::new(usize_at(&case["tabSize"])).unwrap(),
                indent_unit: usize_at(&case["unit"]),
            },
        )
        .unwrap()
}

fn assert_snapshot<M: StreamParser>(doc: &StreamDocument<'_, M>, case: &Value, mode: &str) {
    let source = doc.text().as_str();
    assert_eq!(source, case["source"].as_str().unwrap());
    let label = || format!("{mode}: {}", case["id"]);
    let strings: Vec<_> = doc
        .tokens(0..source.len())
        .unwrap()
        .filter(|token| token.tags.iter().any(|tag| tag.name() == "string"))
        .map(|token| [token.range.start, token.range.end])
        .collect();
    assert_eq!(json!(strings), case["strings"], "{}", label());
    let indents: Vec<_> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .map(|pos| (pos, doc.indentation(pos, Default::default()).unwrap()))
        .collect();
    assert_eq!(json!(indents), case["indents"], "{}", label());
}

#[test]
fn matches_pinned_stock_sql_delimiter_indentation() {
    for case in cases() {
        for export in case["exports"].as_array().unwrap() {
            let name = export.as_str().unwrap();
            let mode = LegacyMode::from_export("@codemirror/legacy-modes/mode/sql", name).unwrap();
            assert_snapshot(&parse(mode.language(), &case), &case, name);
        }
    }
}

#[test]
fn matches_pinned_sql_factory_delimiter_indentation() {
    let language = sql(Default::default()).language();
    for case in cases() {
        assert_snapshot(&parse(&language, &case), &case, "sql factory");
    }
}

#[test]
fn editing_and_repairing_a_sql_string_updates_nested_alignment() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let supplementary = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let from = bmp["source"].as_str().unwrap().find('β').unwrap();
    let mut doc = parse(LegacyMode::StandardSql.language(), &bmp);
    assert_snapshot(&doc, &bmp, "standardSQL");
    for (old, new, expected) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
        let change = Change::new(from..from + old.len_utf8(), new.to_string());
        doc.apply_changes(&ChangeSet::single(change).unwrap())
            .unwrap();
        assert_snapshot(&doc, expected, "standardSQL after edit");
    }
}
