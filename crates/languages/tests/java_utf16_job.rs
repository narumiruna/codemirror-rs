use codemirror_languages::{
    language::{
        java::{JavaParseStep, JavaTop, JavaUnitParseJob},
        lezer::{NodeProp, ParseError, SyntaxTree},
    },
    language_data::{NativeLanguage, java_language},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/java_utf16_job.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn top(row: &Value) -> JavaTop {
    match row["top"].as_str().unwrap() {
        "Program" => JavaTop::Program,
        "ClassContent" => JavaTop::ClassContent,
        other => panic!("unknown root {other}"),
    }
}

fn rows(tree: &SyntaxTree) -> Value {
    assert!(!tree.has_incremental_state());
    let mut nodes = Vec::new();
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        let range = node.range();
        nodes.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!({"nodes":nodes})
}

fn snapshot(step: &Result<JavaParseStep, ParseError>, upto: usize, len: usize) -> Value {
    match step {
        Ok(step) => {
            let output = step.output.as_ref().unwrap();
            assert_eq!(output.language(), NativeLanguage::Java);
            assert_eq!(output.parsed_to, upto);
            assert_eq!(output.complete, upto == len);
            rows(&output.tree)
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset":offset}),
        Err(error) => panic!("unexpected parse error: {error}"),
    }
}

fn single_rounds(job: &mut JavaUnitParseJob, upto: usize) -> Result<JavaParseStep, ParseError> {
    for _ in 0..1024 {
        let step = job.advance(upto, 1)?;
        assert!(step.rounds <= 1);
        if step.output.is_some() {
            return Ok(step);
        }
        assert_eq!((step.rounds, step.output_work), (1, 0));
    }
    panic!("did not reach cutoff {upto}");
}

#[test]
fn cold_and_resumed_java_jobs_match_pinned_unit_cutoffs() {
    for row in fixtures().filter(|r| r["stages"].is_array()) {
        let language = java_language().configure(Some(top(&row)), row["strict"].as_bool(), None);
        let source = units(&row["units"]);
        let mut resumed = Some(language.parse_job_utf16(source.clone()));
        for stage in row["stages"].as_array().unwrap() {
            let upto = at(&stage[0]);
            let cold = language.parse_job_utf16(source.clone()).advance(upto, 1024);
            let case = format!(
                "{} {} at {upto}, strict: {}",
                row["top"], row["name"], row["strict"]
            );
            assert_eq!(
                snapshot(&cold, upto, source.len()),
                stage[1],
                "cold: {case}"
            );
            if let Some(job) = resumed.as_mut() {
                let warm = single_rounds(job, upto);
                assert_eq!(
                    snapshot(&warm, upto, source.len()),
                    stage[1],
                    "resumed: {case}"
                );
                if warm.is_err() {
                    resumed = None;
                } else if upto < source.len() {
                    let cached = job.advance(upto, 0);
                    assert_eq!(cached.as_ref().unwrap().rounds, 0, "cache: {case}");
                    assert_eq!(
                        snapshot(&cached, upto, source.len()),
                        stage[1],
                        "cache: {case}"
                    );
                }
            }
        }
    }
}

#[test]
fn verified_unread_tails_keep_java_context_and_configured_rows() {
    for row in fixtures().filter(|r| r["name"] == "unread tail") {
        let marker = NodeProp::new();
        let language = java_language()
            .configure(Some(top(&row)), row["strict"].as_bool(), None)
            .with_node_props(&[marker.add(|row| row.is_top().then_some(42))]);
        let before = units(&row["before"]);
        let after = units(&row["after"]);
        let stop = at(&row["stop"]);
        let unchanged = at(&row["unchanged"]);
        let mut job = language.parse_job_utf16(before.clone());
        let staged = single_rounds(&mut job, stop);
        assert_eq!(snapshot(&staged, stop, before.len()), row["staged"]);
        let mut wrong = after.clone();
        let low = wrong
            .iter_mut()
            .find(|unit| (0xdc00..=0xdfff).contains(*unit))
            .unwrap();
        *low = 0xdc00;
        assert!(!job.rebind_unread_tail(wrong, unchanged));
        assert!(!job.rebind_unread_tail(after[..unchanged].to_vec(), unchanged));
        assert!(job.rebind_unread_tail(after.clone(), unchanged));
        let resumed = single_rounds(&mut job, after.len());
        assert_eq!(
            snapshot(&resumed, after.len(), after.len()),
            row["complete"]
        );
        assert_eq!(
            resumed.unwrap().output.unwrap().tree.root().prop(&marker),
            Some(&42)
        );
        assert_eq!(snapshot(&staged, stop, before.len()), row["staged"]);
        assert!(!job.rebind_unread_tail(after, unchanged));
    }
}
