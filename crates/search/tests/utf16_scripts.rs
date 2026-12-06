use std::ops::Range;

use codemirror_search::utf16::{RegExpCursor, RegExpMatch};
use codemirror_state::utf16::Text;

const FIXTURE: &str = include_str!("fixtures/utf16_scripts.tsv");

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
    pattern: &str,
    range: Range<usize>,
    ignore_case: bool,
) -> RegExpCursor<'a> {
    RegExpCursor::in_range(
        doc,
        &pattern.encode_utf16().collect::<Vec<_>>(),
        range,
        ignore_case,
    )
    .unwrap_or_else(|error| panic!("{pattern}: {error}"))
}

fn fingerprint(doc: &Text, pattern: &str, ignore_case: bool) -> String {
    let mut count = 0;
    let mut hash = 0x811c9dc5u32;
    for hit in cursor(doc, pattern, 0..doc.len(), ignore_case) {
        count += 1;
        for pos in [hit.range.start, hit.range.end] {
            hash = (hash ^ u32::try_from(pos).unwrap()).wrapping_mul(0x1000193);
        }
    }
    format!("{count}:{hash:x}")
}

#[test]
fn every_script_value_and_exact_alias_match_pinned_cursors() {
    for row in rows("audit") {
        let [aliases, wire, sc, scx] = row[..] else {
            panic!("invalid audit row: {row:?}");
        };
        let doc = document(wire);
        let short = aliases.split(',').next().unwrap();
        for (prefixes, checks) in [(["sc", "Script"], sc), (["scx", "Script_Extensions"], scx)] {
            let variants = [("p", false), ("P", false), ("p", true), ("P", true)];
            for ((escape, ignore_case), expected) in variants.into_iter().zip(checks.split(',')) {
                let pattern = format!(r"\{escape}{{{}={short}}}+", prefixes[0]);
                assert_eq!(
                    fingerprint(&doc, &pattern, ignore_case),
                    expected,
                    "{pattern}, ignore_case={ignore_case}"
                );
            }
            let expected = checks.split(',').next().unwrap();
            for alias in aliases.split(',') {
                for prefix in prefixes {
                    let pattern = format!(r"\p{{{prefix}={alias}}}+");
                    assert_eq!(fingerprint(&doc, &pattern, false), expected, "{pattern}");
                }
            }
        }
    }
}

#[test]
fn script_names_are_not_loosely_matched() {
    let doc = document("41,3b1");
    for row in rows("invalid") {
        let source: Vec<_> = row[0].encode_utf16().collect();
        assert!(RegExpCursor::new(&doc, &source).is_err(), "{}", row[0]);
    }
}

#[test]
fn script_repeats_preserve_capture_units_and_window_ranges() {
    for row in rows("cursor") {
        let [name, wire, pattern, ignore_case, from, to, hits] = row[..] else {
            panic!("invalid cursor row: {row:?}");
        };
        let doc = document(wire);
        let actual: Vec<_> = cursor(
            &doc,
            pattern,
            from.parse().unwrap()..to.parse().unwrap(),
            ignore_case == "1",
        )
        .collect();
        let expected: Vec<_> = hits
            .split_terminator(';')
            .map(|wire| {
                let mut fields = wire.split(':');
                let range = fields.next().unwrap().parse().unwrap()
                    ..fields.next().unwrap().parse().unwrap();
                let captures = fields
                    .map(|part| (part != "-").then(|| units(part)))
                    .collect();
                RegExpMatch { range, captures }
            })
            .collect();
        assert_eq!(actual, expected, "{name}");
    }
}
