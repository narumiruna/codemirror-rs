use codemirror_rs::{
    language::{
        lezer::{LrParseStep, NodeProp, ParseError, SyntaxTree},
        wast::{WastUnitParseJob, parse_raw_utf16},
    },
    language_data::{NativeLanguage, wast_language},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/wast_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn rows(tree: SyntaxTree) -> Value {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!({"rows": rows})
}

fn error(error: ParseError) -> Value {
    match error {
        ParseError::UnexpectedToken { offset, .. } => json!({"offset": offset}),
        _ => panic!("unexpected WAST error: {error}"),
    }
}

fn unit_rows(step: LrParseStep, at: usize, len: usize) -> Value {
    let output = step.output.expect("cutoff tree");
    assert_eq!(output.language(), NativeLanguage::Wast);
    assert_eq!(output.parsed_to, at);
    assert_eq!(output.complete, at == len);
    assert!(output.tree.root().range().end >= at);
    rows(output.tree)
}

fn one_round_at_a_time(job: &mut WastUnitParseJob, at: usize) -> Result<LrParseStep, ParseError> {
    for _ in 0..4096 {
        let step = job.advance(at, 1)?;
        assert!(step.rounds <= 1);
        if step.output.is_some() || step.rounds == 0 {
            return Ok(step);
        }
    }
    panic!("job should reach the cutoff");
}

#[test]
fn exact_wast_direct_and_resumed_unit_trees_match_pinned_cuts() {
    for row in fixtures().filter(|row| row["stages"].is_array()) {
        let strict = row["strict"].as_bool().unwrap();
        let language = wast_language().configure(Some(strict), None);
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        assert_eq!(
            language.parse_utf16(&units).map_or_else(error, rows),
            row["direct"],
            "{} strict={strict}",
            row["name"]
        );
        assert_eq!(
            parse_raw_utf16(&units, strict).map_or_else(error, rows),
            row["direct"]
        );
        let mut job = language.parse_job_utf16(units.clone());
        for stage in row["stages"].as_array().unwrap() {
            let stop = stage[0].as_u64().unwrap() as usize;
            let expected = &stage[1];
            let check = |step: Result<_, _>| {
                assert_eq!(
                    &step.map_or_else(error, |step| unit_rows(step, stop, units.len())),
                    expected,
                    "{} strict={strict} at {stop}",
                    row["name"]
                );
            };
            check(language.parse_job_utf16(units.clone()).advance(stop, 4096));
            let resumed = one_round_at_a_time(&mut job, stop);
            if resumed.as_ref().is_ok_and(|s| s.output.is_none()) {
                assert!(expected.get("offset").is_some());
            } else {
                check(resumed);
            }
        }
    }
}

#[test]
fn rebind_unread_wast_units_keeps_live_frontier_and_rows() {
    for row in fixtures().filter(|row| row["name"] == "tail edit") {
        let strict = row["strict"].as_bool().unwrap();
        let marker = NodeProp::new();
        let language = wast_language()
            .configure(Some(strict), None)
            .with_node_props(&[marker.add(|node| node.is_top().then_some(7))]);
        let before: Vec<u16> = serde_json::from_value(row["before"].clone()).unwrap();
        let after: Vec<u16> = serde_json::from_value(row["after"].clone()).unwrap();
        let stop = row["stop"].as_u64().unwrap() as usize;
        let tail = row["tail"].as_u64().unwrap() as usize;
        let len = before.len();
        let mut job = language.parse_job_utf16(before);
        let prefix = job.advance(stop, 4096).unwrap();
        let rounds = prefix.rounds;
        assert_eq!(
            prefix.output.as_ref().unwrap().tree.root().prop(&marker),
            Some(&7)
        );
        assert_eq!(unit_rows(prefix, stop, len), row["prefix"]);
        let mut changed_pair = after.clone();
        changed_pair[4] = 0xdc00;
        assert!(!job.rebind_unread_tail(changed_pair, tail));
        assert!(job.rebind_unread_tail(after.clone(), tail));
        let resumed = job.advance(after.len(), 4096).unwrap();
        let cold = language
            .parse_job_utf16(after.clone())
            .advance(after.len(), 4096)
            .unwrap();
        assert!(rounds > 0);
        assert_eq!(rounds + resumed.rounds, cold.rounds);
        assert_eq!(
            unit_rows(resumed, after.len(), after.len()),
            row["complete"]
        );
        assert_eq!(unit_rows(cold, after.len(), after.len()), row["complete"]);
        assert!(!job.rebind_unread_tail(after, tail));
    }
}

#[test]
fn completed_unit_job_does_not_retain_a_previous_string_miss_after_repair() {
    let source = "\"\\".repeat(2048);
    let failed: Vec<_> = source.encode_utf16().collect();
    let mut fixed = failed.clone();
    fixed.extend([u16::from(b'x'), u16::from(b'"')]);
    for (input, expected) in [(failed, "⚠"), (fixed, "String")] {
        let len = input.len();
        let mut job = wast_language().parse_job_utf16(input);
        let out = job.advance(len, len + 2).unwrap().output.unwrap();
        assert!(out.complete);
        let leaf = out.tree.root().children().next().unwrap();
        assert_eq!((leaf.name(), leaf.range()), (expected, 0..len));
        let closed = job.advance(len, 1).unwrap();
        assert_eq!((closed.rounds, closed.output_work), (0, 0));
        assert!(closed.output.is_none());
    }
}
