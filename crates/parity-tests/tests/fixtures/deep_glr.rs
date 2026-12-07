use std::ops::Range;

use codemirror_rs::language::lezer::{LrParseStep, ParseError, SyntaxTree};
use serde_json::Value;

pub fn fixture(lang: &str) -> Value {
    include_str!("deep_glr.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .find(|row| row["lang"] == lang)
        .unwrap()
}

pub fn packed(tree: &SyntaxTree) -> String {
    let mut flags = String::new();
    let mut pending = vec![tree.root()];
    while let Some(node) = pending.pop() {
        flags.push(if node.is_packed() { '1' } else { '0' });
        pending.extend(node.children().rev());
    }
    flags
}

pub fn disjoint(
    row: &Value,
    parse: impl FnOnce(&[u16], &[Range<usize>]) -> Result<SyntaxTree, ParseError>,
    rows: impl Fn(&str, &SyntaxTree) -> Value,
) {
    let input = row["input"].as_str().unwrap();
    let ranges: Vec<_> = row["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["from"].as_u64().unwrap() as usize..r["to"].as_u64().unwrap() as usize)
        .collect();
    let tree = parse(&input.encode_utf16().collect::<Vec<_>>(), &ranges).unwrap();
    assert_eq!(packed(&tree), row["packed"]["ranged"]);
    let span = ranges.first().unwrap().start..ranges.last().unwrap().end;
    assert_eq!(rows(&input[span], &tree), row["ranged"], "disjoint input");
}

pub fn staged(
    row: &Value,
    strict: bool,
    mut advance: impl FnMut(usize, usize) -> Result<LrParseStep, ParseError>,
    rows: impl Fn(&str, &SyntaxTree) -> Value,
) {
    let source = row["source"].as_str().unwrap();
    let cut = row["cut"].as_u64().unwrap() as usize;
    for (stop, expected) in [
        (cut, &row["stages"][usize::from(strict)]),
        (source.len(), &row["full"]),
    ] {
        let output = (0..=source.len())
            .find_map(|_| {
                let step = advance(stop, 8).unwrap();
                assert!(step.rounds <= 8);
                step.output
            })
            .expect("bounded parse must finish");
        assert_eq!(output.complete, stop == source.len());
        assert_eq!(output.parsed_to, stop);
        let flags = if output.complete {
            &row["packed"]["full"]
        } else {
            &row["packed"]["stages"][usize::from(strict)]
        };
        assert_eq!(packed(&output.tree), *flags, "packed cutoff {stop}");
        let end = output.tree.root().range().end;
        assert_eq!(
            rows(&source[..end], &output.tree),
            *expected,
            "cutoff {stop}"
        );
    }
}
