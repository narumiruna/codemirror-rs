//! Raw string diff and display ranges from SHA-512-verified @codemirror/merge 6.13.0.
use std::{
    fs::File,
    io::{BufRead, BufReader},
    time::Duration,
};

use codemirror_merge::{
    DiffConfig, Utf16Diff, Utf16DiffChange, diff_utf16, presentable_diff_utf16,
};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/merge_diff_utf16.jsonl");

fn units(value: &Value) -> Vec<u16> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|unit| u16::try_from(unit.as_u64().unwrap()).unwrap())
        .collect()
}

fn ranges(diff: &Utf16Diff) -> Vec<[usize; 4]> {
    diff.changes
        .iter()
        .map(|ch| [ch.a.start, ch.a.end, ch.b.start, ch.b.end])
        .collect()
}

fn assert_gaps(a: &[u16], b: &[u16], changes: &[Utf16DiffChange], context: &str) {
    let (mut end_a, mut end_b) = (0, 0);
    let mut rebuilt = Vec::with_capacity(b.len());
    for ch in changes {
        assert!(
            a.get(ch.a.clone()).is_some() && b.get(ch.b.clone()).is_some(),
            "{context}"
        );
        assert!(end_a <= ch.a.start && end_b <= ch.b.start, "{context}");
        assert_eq!(&a[end_a..ch.a.start], &b[end_b..ch.b.start], "{context}");
        rebuilt.extend_from_slice(&a[end_a..ch.a.start]);
        rebuilt.extend_from_slice(&b[ch.b.clone()]);
        (end_a, end_b) = (ch.a.end, ch.b.end);
    }
    assert_eq!(&a[end_a..], &b[end_b..], "{context}");
    rebuilt.extend_from_slice(&a[end_a..]);
    assert_eq!(rebuilt, b, "{context}");
}

#[test]
fn pinned_unit_offsets_and_unchanged_gaps() {
    for line in FIXTURE.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let (a, b) = (units(&row["a"]), units(&row["b"]));
        let config = DiffConfig {
            scan_limit: usize::try_from(row["scanLimit"].as_u64().unwrap()).unwrap(),
        };
        let raw = config.diff_utf16(&a, &b);
        let display = config.presentable_diff_utf16(&a, &b);
        if config == DiffConfig::default() {
            assert_eq!(diff_utf16(&a, &b), raw, "{name}");
            assert_eq!(presentable_diff_utf16(&a, &b), display, "{name}");
        }
        assert_eq!(raw.precise, display.precise, "{name}");
        match name {
            "myers-at-limit"
            | "zero-limit-retains-seed"
            | "pair-edge-after-seed"
            | "pair-edge-at-zero-limit"
            | "pair-edge-joins-display"
            | "pair-edge-after-containment"
            | "mixed-32-185"
            | "mixed-500-148" => assert!(raw.precise, "{name}"),
            "myers-over-limit"
            | "coarse-at-limit"
            | "coarse-over-limit"
            | "coarse-floor-299"
            | "coarse-floor-300"
            | "zero-limit-replaces" => {
                assert!(!raw.precise, "{name}");
            }
            _ => (),
        }
        for (kind, result) in [("raw", raw), ("display", display)] {
            let context = format!("{name} {kind}");
            assert_gaps(&a, &b, &result.changes, &context);
            assert_eq!(json!(ranges(&result)), row[kind], "{context}");
        }
    }
}

// Generate the larger matrix with the fixture generator's --audit option.
// Set MERGE_UTF16_AUDIT to that JSONL file and run this test with --ignored.
#[test]
#[ignore = "requires the generated offline audit matrix"]
fn pinned_unit_audit() {
    check_unit_audit("MERGE_UTF16_AUDIT", (26_315, 21));
}

// Generate this matrix with --audit-expanded and set MERGE_UTF16_EXPANDED_AUDIT.
#[test]
#[ignore = "requires the expanded offline audit matrix"]
fn pinned_unit_expanded_audit() {
    check_unit_audit("MERGE_UTF16_EXPANDED_AUDIT", (629_535, 426));
}

fn check_unit_audit(variable: &str, rows: (usize, usize)) {
    let audit = File::open(std::env::var_os(variable).unwrap()).unwrap();
    let (mut compared, mut unavailable) = (0, 0);
    let mut different = [Vec::new(), Vec::new()];
    for line in BufReader::new(audit).lines() {
        let row: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let name = row["name"].as_str().unwrap();
        let (a, b) = (units(&row["a"]), units(&row["b"]));
        let config = DiffConfig {
            scan_limit: usize::try_from(row["scanLimit"].as_u64().unwrap()).unwrap(),
        };
        let available = row["upstreamError"].is_null();
        compared += usize::from(available);
        unavailable += usize::from(!available);
        let results = [
            config.diff_utf16(&a, &b),
            config.presentable_diff_utf16(&a, &b),
        ];
        for (i, (kind, result)) in ["raw", "display"].into_iter().zip(results).enumerate() {
            let context = format!("{name} {kind}");
            assert_gaps(&a, &b, &result.changes, &context);
            if available && json!(ranges(&result)) != row[kind] {
                different[i].push(name.to_owned());
            }
        }
    }
    let counts = different.each_ref().map(Vec::len);
    eprintln!(
        "compared: {compared}; no valid upstream result: {unavailable}; different raw/display ranges: {counts:?}"
    );
    assert_eq!((compared, unavailable), rows);
    assert_eq!(counts, [0, 0], "{different:?}");
}

#[test]
fn malformed_pair_that_stalls_upstream_still_returns_valid_ranges() {
    let a = [0xd800, 0xdc00];
    let b = [0xd800, 10, 0xdc00];
    for result in [diff_utf16(&a, &b), presentable_diff_utf16(&a, &b)] {
        assert!(!result.changes.is_empty());
        assert_gaps(&a, &b, &result.changes, "LF between surrogate units");
    }
}

#[test]
fn reversed_tail_with_unequal_gaps_falls_back_before_presentation() {
    // short-83-213 in the expanded audit: the pin does not return a script
    // with equal gaps. Keep the matching suffix and replace the rest.
    let a = [0xdc00, 97, 0xdc00];
    let b = [97, 0xdc00, 0xd800, 0xdc00];
    for result in [diff_utf16(&a, &b), presentable_diff_utf16(&a, &b)] {
        assert!(!result.precise);
        assert_eq!(ranges(&result), [[0, 2, 0, 3]]);
        assert_gaps(&a, &b, &result.changes, "reversed tail");
    }
}

#[test]
fn utf16_timeout_wrappers_take_zero_or_max_duration() {
    let a = [0xd800, 0x61, 0x62, 0x0d, 0x0a, 0xd83d, 0xde00];
    let b = [0xd800, 0x62, 0x61, 0x0d, 0x0a, 0xd83d, 0xde00];
    let config = DiffConfig::default();
    for timeout in [Duration::ZERO, Duration::MAX] {
        assert_eq!(
            config.diff_utf16_with_timeout(&a, &b, timeout),
            diff_utf16(&a, &b)
        );
        assert_eq!(
            config.presentable_diff_utf16_with_timeout(&a, &b, timeout),
            presentable_diff_utf16(&a, &b)
        );
    }
}
