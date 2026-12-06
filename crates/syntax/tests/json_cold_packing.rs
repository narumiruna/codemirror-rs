#[path = "fixtures/cold_json.rs"]
mod fixture;

use std::sync::LazyLock;

use codemirror_syntax::{Parser, SyntaxNode, SyntaxTree, session::RecoveringSession};

static STOCK_JSON: LazyLock<Parser> = LazyLock::new(Parser::stock_json);

fn named(tree: &SyntaxTree) -> (usize, String) {
    let mut hash = 2_166_136_261;
    let mut count = 0;
    fixture::named(tree.root(), |row| {
        fixture::hash(&mut hash, row.iter().copied());
        count += 1;
    });
    (count, format!("{hash:08x}"))
}

#[test]
fn cold_utf16_named_rows_match_lezer() {
    let parser = Parser::stock_json();
    let mut failures = Vec::new();
    for row in fixture::rows().filter(|row| row[2] != "error" && !fixture::needs_native(row[0])) {
        let units = fixture::input(row[0]);
        assert_eq!(units.len(), row[1].parse::<usize>().unwrap());
        for strict in [true, false] {
            let tree = parser.parse_json_units(&units, strict).unwrap();
            let (count, hash) = named(&tree);
            if (count, hash.as_str()) != (row[2].parse().unwrap(), row[3]) {
                failures.push(format!(
                    "{} strict={strict}: {count} {hash}, expected {} {}",
                    row[0], row[2], row[3]
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn whole_input_jobs_match_pinned_named_rows_at_eof() {
    for row in fixture::rows().filter(|row| row[2] != "error" && !fixture::needs_native(row[0])) {
        let units = fixture::input(row[0]);
        let expected = (row[2].parse::<usize>().unwrap(), row[3]);
        for strict in [true, false] {
            for stage_first in [true, false] {
                let mut job = RecoveringSession::new_json_units(&STOCK_JSON, units.clone(), strict);
                if stage_first {
                    loop {
                        let step = job.advance(units.len() - 1, 128).unwrap();
                        if let Some((_, complete)) = step.output {
                            assert!(!complete, "{}", row[0]);
                            break;
                        }
                        assert!(step.rounds > 0);
                    }
                }
                let (tree, complete) = loop {
                    let step = job.advance(units.len(), 128).unwrap();
                    if let Some(output) = step.output {
                        break output;
                    }
                    assert!(step.rounds > 0);
                };
                assert!(complete, "{}", row[0]);
                assert_eq!(tree.root().range(), 0..units.len());
                let (count, hash) = named(&tree);
                assert_eq!(
                    (count, hash.as_str()),
                    expected,
                    "{} strict={strict} stage_first={stage_first}",
                    row[0]
                );
            }
        }
    }
}

#[test]
fn whole_input_jobs_preserve_native_geometry_for_unrepresentable_packing() {
    for row in fixture::rows().filter(|row| fixture::needs_native(row[0])) {
        let units = fixture::input(row[0]);
        for strict in [true, false] {
            let mut job = RecoveringSession::new_json_units(&STOCK_JSON, units.clone(), strict);
            let step = job.advance(units.len(), units.len() + 1).unwrap();
            let (tree, complete) = step.output.unwrap();
            assert!(complete, "{}", row[0]);
            let native = STOCK_JSON.parse_json_units(&units, strict).unwrap();
            assert_eq!(named(&tree), named(&native), "{}", row[0]);
        }
    }
}

#[test]
fn disjoint_unit_inputs_match_pinned_deep_named_rows() {
    let original = fixture::input("array-2503-1021");
    let origin = 3;
    for row in include_str!("fixtures/json_ranged_packing.tsv").lines() {
        let fields: Vec<_> = row.split('\t').collect();
        let seam: usize = fields[0].parse().unwrap();
        let gap: usize = fields[1].parse().unwrap();
        let strict = fields[2] == "1";
        let len: usize = fields[3].parse().unwrap();
        let expected = (fields[4].parse::<usize>().unwrap(), fields[5]);
        let end = origin + len;
        let mut units = vec![u16::from(b'!'); origin];
        units.extend_from_slice(&original[..seam]);
        units.resize(units.len() + gap, u16::from(b'#'));
        units.extend_from_slice(&original[seam..]);
        assert_eq!(units.len(), end);
        units.extend([u16::from(b'?'); 3]);
        let ranges = [origin..origin + seam, origin + seam + gap..end];
        let tree = STOCK_JSON
            .parse_json_unit_ranges(&units, &ranges, strict)
            .unwrap();
        let mut job =
            RecoveringSession::new_json_unit_ranges(&STOCK_JSON, units, &ranges, strict).unwrap();
        let (staged, complete) = job.advance(len - 1, len).unwrap().output.unwrap();
        assert!(!complete);
        let (output, complete) = job.advance(len, 1).unwrap().output.unwrap();
        assert!(complete);
        for tree in [&tree, &staged, &output] {
            assert_eq!(tree.root().range(), 0..len);
            let (count, hash) = named(tree);
            assert_eq!((count, hash.as_str()), expected, "{row}");
        }
    }
}

#[test]
fn cold_utf16_strict_errors_match_lezer() {
    let parser = Parser::stock_json();
    for row in fixture::rows().filter(|row| row[2] == "error") {
        let units = fixture::input(row[0]);
        assert_eq!(units.len(), row[1].parse::<usize>().unwrap());
        let err = parser.parse_json_units(&units, true).unwrap_err();
        err.map_offset(|offset| {
            assert_eq!(
                offset,
                row[3].parse::<usize>().unwrap(),
                "{}: {err:?}",
                row[0]
            );
            offset
        });
    }
}
