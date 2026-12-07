use codemirror_languages::language::sql::SqlDialect;
use serde_json::{Value, json};
fn mix(h: u32, v: u32) -> u32 {
    (h ^ v).wrapping_mul(16777619)
}
fn shape(doc: &str) -> [u32; 2] {
    let lang = SqlDialect::StandardSql.language();
    let units: Vec<_> = doc.encode_utf16().collect();
    let tree = lang
        .parse_raw_utf16(&units, false)
        .unwrap_or_else(|e| panic!("{doc:?}: {e:?}"));
    let mut named = 2166136261;
    let mut packed = named;
    let mut stack = vec![(0, tree.raw().root())];
    while let Some((d, n)) = stack.pop() {
        for v in [d, usize::from(n.term()), n.range().start, n.range().end] {
            named = mix(named, v as u32);
        }
        packed = mix(packed, u32::from(n.is_packed()));
        stack.extend(n.children().rev().map(|c| (d + 1, c)));
    }
    [named, packed]
}
#[test]
fn recovered_terms_ranges_and_buffer_rows_match_the_pinned_parser() {
    let pin: Value = serde_json::from_str(include_str!("fixtures/sql_repair_sweep.json")).unwrap();
    for control in pin["controls"].as_array().unwrap() {
        let doc = control[0].as_str().unwrap();
        assert_eq!(json!(shape(doc)), control[1], "{doc:?}");
    }
    let terms = pin["terms"].as_array().unwrap();
    let mut seed = 42u32;
    for (batch, expected) in pin["chunks"].as_array().unwrap().iter().enumerate() {
        let mut sums = [2166136261; 2];
        for i in batch * 500..(batch + 1) * 500 {
            let mut doc = String::new();
            for _ in 0..=i % 48 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                doc.push_str(terms[(seed >> 7) as usize % terms.len()].as_str().unwrap());
            }
            let h = shape(&doc);
            sums = [mix(sums[0], h[0]), mix(sums[1], h[1])];
        }
        assert_eq!(json!(sums), *expected, "batch {batch}");
    }
}
