use std::ops::Range;

use codemirror_search::{
    SearchOptions,
    utf16::{RegExpCursor, RegExpMatch, SearchQuery},
};
use codemirror_state::utf16::Text;

const FIXTURE: &str = include_str!("fixtures/utf16_binary_properties.tsv");

fn rows(kind: &str) -> impl Iterator<Item = Vec<&'static str>> {
    FIXTURE
        .lines()
        .filter_map(move |row| row.strip_prefix(kind)?.strip_prefix('\t'))
        .map(|row| row.split('\t').collect())
}

fn units(wire: &str) -> Vec<u16> {
    wire.split(',')
        .filter(|part| !part.is_empty())
        .map(|part| u16::from_str_radix(part, 16).unwrap())
        .collect()
}

fn document(wire: &str) -> Text {
    let lines: Vec<_> = wire.split('/').map(units).collect();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn cursor<'a>(
    doc: &'a Text,
    source: &str,
    range: Range<usize>,
    ignore_case: bool,
) -> RegExpCursor<'a> {
    RegExpCursor::in_range(
        doc,
        &source.encode_utf16().collect::<Vec<_>>(),
        range,
        ignore_case,
    )
    .unwrap_or_else(|error| panic!("{source}: {error}"))
}

fn fingerprint(doc: &Text, source: &str, ignore_case: bool) -> String {
    let mut count = 0;
    let mut hash = 0x811c9dc5u32;
    for hit in cursor(doc, source, 0..doc.len(), ignore_case) {
        count += 1;
        for pos in [hit.range.start, hit.range.end] {
            hash = (hash ^ u32::try_from(pos).unwrap()).wrapping_mul(0x1000193);
        }
    }
    format!("{count}:{hash:x}")
}

#[test]
fn every_binary_property_and_exact_alias_matches_pinned_search() {
    let doc = document(rows("probe").next().unwrap()[0]);
    for row in rows("audit") {
        let [aliases, checks] = row[..] else {
            panic!("invalid audit row: {row:?}");
        };
        let first = aliases.split(',').next().unwrap();
        let variants = [('p', false), ('P', false), ('p', true), ('P', true)];
        for ((escape, ignore_case), expected) in variants.into_iter().zip(checks.split(',')) {
            let source = format!(r"\{escape}{{{first}}}+");
            assert_eq!(
                fingerprint(&doc, &source, ignore_case),
                expected,
                "{source}, ignore_case={ignore_case}"
            );
        }
        let expected = checks.split(',').next().unwrap();
        for alias in aliases.split(',').skip(1) {
            let source = format!(r"\p{{{alias}}}+");
            assert_eq!(fingerprint(&doc, &source, false), expected, "{source}");
        }
    }
}

#[test]
fn both_tiers_reject_invalid_aliases_and_properties_not_in_stock_search() {
    let doc = document("61");
    for row in rows("invalid") {
        let source: Vec<_> = row[0].encode_utf16().collect();
        for ignore_case in [false, true] {
            assert!(
                RegExpCursor::in_range(&doc, &source, 0..doc.len(), ignore_case).is_err(),
                "{}",
                row[0]
            );
            let query = SearchQuery::from_input(
                &source,
                SearchOptions {
                    regexp: true,
                    case_sensitive: !ignore_case,
                    ..SearchOptions::default()
                },
            );
            assert!(!query.is_valid(), "{}", row[0]);
        }
    }
}

#[test]
fn binary_property_repeats_keep_pinned_captures_and_window_ranges() {
    for row in rows("cursor") {
        let [name, wire, source, ignore_case, from, to, hits] = row[..] else {
            panic!("invalid cursor row: {row:?}");
        };
        let doc = document(wire);
        let range = from.parse().unwrap()..to.parse().unwrap();
        let actual: Vec<_> = cursor(&doc, source, range, ignore_case == "1").collect();
        let expected: Vec<_> = hits
            .split_terminator(';')
            .map(|wire| {
                let mut parts = wire.split(':');
                let range =
                    parts.next().unwrap().parse().unwrap()..parts.next().unwrap().parse().unwrap();
                let captures = parts
                    .map(|part| (part != "-").then(|| units(part)))
                    .collect();
                RegExpMatch { range, captures }
            })
            .collect();
        assert_eq!(actual, expected, "{name}");
    }
}
