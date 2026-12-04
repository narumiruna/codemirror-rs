use codemirror_rs::{
    language::{
        lezer::{NodeProp, ParseError, SyntaxTree},
        lezer_grammar::{LezerParseStep, LezerUnitParseJob, parse_raw_utf16},
    },
    language_data::{NativeLanguage, lezer_language},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_utf16_job.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn nodes(tree: &SyntaxTree) -> Value {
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
    json!({"nodes": rows})
}

fn result(step: Result<LezerParseStep, ParseError>, at: usize, len: usize) -> Value {
    match step {
        Ok(step) => {
            let output = step.output.expect("cutoff should produce a tree");
            assert_eq!(output.language(), NativeLanguage::LezerGrammar);
            assert_eq!(output.parsed_to, at);
            assert_eq!(output.complete, at == len);
            assert!(output.tree.root().range().end >= at);
            assert!(output.tree.root().range().end <= len);
            nodes(&output.tree)
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected parse error: {error}"),
    }
}

fn one_round_at_a_time(
    job: &mut LezerUnitParseJob,
    at: usize,
) -> Result<LezerParseStep, ParseError> {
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
fn exact_cutoffs_match_cold_and_resumed_pinned_grammar_trees() {
    for row in fixtures().filter(|row| row["stages"].is_array()) {
        let strict = row["strict"].as_bool().unwrap();
        let language = lezer_language().configure(Some(strict), None);
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let mut job = language.parse_job_utf16(units.clone());
        for entry in row["stages"].as_array().unwrap() {
            let at = entry[0].as_u64().unwrap() as usize;
            let expected = &entry[1];
            let cold = language.parse_job_utf16(units.clone()).advance(at, 4096);
            assert_eq!(
                result(cold, at, units.len()),
                *expected,
                "{}: {at}",
                row["name"]
            );
            let step = one_round_at_a_time(&mut job, at);
            if step.as_ref().is_ok_and(|step| step.output.is_none()) {
                // An earlier live error ended the resumed job.
                assert!(expected.get("offset").is_some());
                continue;
            }
            assert_eq!(
                result(step, at, units.len()),
                *expected,
                "{}: {at}",
                row["name"]
            );
        }
    }
}

#[test]
fn unread_unit_edit_retains_work_and_configured_rows() {
    for row in fixtures().filter(|row| row["name"] == "tail edit") {
        let strict = row["strict"].as_bool().unwrap();
        let marker = NodeProp::new();
        let language = lezer_language()
            .configure(Some(strict), None)
            .with_node_props(&[marker.add(|node| node.is_top().then_some(7))]);
        let before: Vec<u16> = serde_json::from_value(row["before"].clone()).unwrap();
        let after: Vec<u16> = serde_json::from_value(row["after"].clone()).unwrap();
        let stop = row["stop"].as_u64().unwrap() as usize;
        let tail = row["tail"].as_u64().unwrap() as usize;
        let mut job = language.parse_job_utf16(before);
        let prefix = job.advance(stop, 4096).unwrap();
        let rounds = prefix.rounds;
        let tree = prefix.output.unwrap().tree;
        assert_eq!(tree.root().node_type().unwrap().prop(&marker), Some(&7));
        assert_eq!(nodes(&tree), row["prefix"]);

        let mut different_pair = after.clone();
        different_pair[4] = 0xdc01;
        assert!(!job.rebind_unread_tail(different_pair, tail));
        assert!(!job.rebind_unread_tail(after.clone(), stop - 1));
        assert!(job.rebind_unread_tail(after.clone(), tail));
        let resumed = job.advance(usize::MAX, 4096).unwrap();
        let cold = language
            .parse_job_utf16(after.clone())
            .advance(after.len(), 4096)
            .unwrap();
        assert!(rounds > 0);
        assert_eq!(rounds + resumed.rounds, cold.rounds);
        assert_eq!(
            result(Ok(resumed), after.len(), after.len()),
            row["complete"]
        );
        assert_eq!(
            nodes(&parse_raw_utf16(&after, strict).unwrap()),
            row["complete"]
        );
        assert_eq!(nodes(&tree), row["prefix"]);
        assert!(!job.rebind_unread_tail(after, tail));
    }
}
