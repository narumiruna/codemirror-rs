#[path = "fixtures/cold_json.rs"]
mod fixture;

use codemirror_syntax::{Parser, SyntaxNode, SyntaxTree};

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
