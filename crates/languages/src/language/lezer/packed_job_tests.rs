use codemirror_syntax::{SyntaxTree, session::RecoveringSession};
use serde_json::{Value, json};

use super::Parser;

fn snapshot(tree: &SyntaxTree) -> Value {
    let mut rows = Vec::new();
    let mut packed = String::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let span = node.range();
        rows.push(json!([depth, node.term(), span.start, span.end]));
        packed.push(if node.is_packed() { '1' } else { '0' });
        pending.extend(node.children().rev().map(|n| (depth + 1, n)));
    }
    json!({"rows": rows, "packed": packed})
}

pub(in crate::language) fn verify(parser: &'static Parser, lang: &str) {
    let row = include_str!("../../../../parity-tests/tests/fixtures/deep_glr.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .find(|r| r["lang"] == lang)
        .unwrap();
    let units: Vec<_> = row["input"].as_str().unwrap().encode_utf16().collect();
    let ranges: Vec<_> = row["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["from"].as_u64().unwrap() as usize..r["to"].as_u64().unwrap() as usize)
        .collect();
    let cut = row["rangedCut"].as_u64().unwrap() as usize;
    let end = ranges.last().unwrap().end - ranges[0].start;
    for strict in [false, true] {
        let mut job =
            RecoveringSession::new_lr_unit_ranges(parser.raw(), units.clone(), &ranges, strict)
                .unwrap();
        let (stage, done) = job.advance(cut, end + 1).unwrap().output.unwrap();
        assert!(!done);
        assert_eq!(snapshot(&stage), row["rangedStages"][usize::from(strict)]);
        let (full, done) = job.advance(end, end + 1).unwrap().output.unwrap();
        assert!(done);
        let result = snapshot(&full);
        assert_eq!(result["rows"], row["ranged"]["rows"]);
        assert_eq!(result["packed"], row["packed"]["ranged"]);
    }
}

pub(in crate::language) fn verify_completed_prefix(
    source: &str,
    start: impl Fn(&str) -> RecoveringSession,
) {
    let cutoff = source.find("before").unwrap();
    let edit = source.rfind('1').unwrap();
    let after = source[..edit].to_owned() + "25" + &source[edit + 1..];
    let mut job = start(source);
    job.enable_completed_prefix();
    let (stage, done) = job.advance(cutoff, 512).unwrap().output.unwrap();
    assert!(!done && stage.root().children().any(|n| n.is_packed()));
    // The exact point of convergence is grammar-specific. Offer subsequent
    // token boundaries; a checkpoint can only capture one live stack.
    for stop in cutoff + 1..edit {
        let _ = job.advance(stop, 512).unwrap();
    }
    assert!(job.advance(source.len(), 4096).unwrap().output.unwrap().1);
    let at = job.completed_prefix().unwrap();
    assert!(job.rebind_unread_tail(after.clone(), edit));
    assert!(
        job.position()
            .is_some_and(|position| position > at && position < edit)
    );
    let full = job.advance(after.len(), 4096).unwrap().output.unwrap().0;
    let fresh = start(&after)
        .advance(after.len(), 4096)
        .unwrap()
        .output
        .unwrap()
        .0;
    assert_eq!(snapshot(&full), snapshot(&fresh));
}
