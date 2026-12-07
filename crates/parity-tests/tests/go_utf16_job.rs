use codemirror_rs::{
    language::{
        go::{GoParseStep, GoUnitParseJob},
        lezer::{NodeProp, ParseError, SyntaxTree},
    },
    language_data::{NativeLanguage, go_language},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/go_utf16_job.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn units(row: &Value) -> Vec<u16> {
    serde_json::from_value(row.clone()).unwrap()
}

fn position(row: &Value) -> usize {
    serde_json::from_value(row.clone()).unwrap()
}

fn rows(tree: &SyntaxTree) -> Value {
    assert!(!tree.has_incremental_state());
    let types = tree.configured_node_types().unwrap();
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        assert!(std::ptr::eq(
            node.node_type().unwrap(),
            types.get(node.term()).unwrap(),
        ));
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

fn error_row(error: ParseError) -> Value {
    match error {
        ParseError::UnexpectedToken { offset, .. } => json!({"offset": offset}),
        _ => panic!("unexpected Go job error: {error}"),
    }
}

fn snapshot(step: GoParseStep, at: usize, len: usize) -> Value {
    let output = step.output.expect("cutoff reached");
    assert_eq!(output.language(), NativeLanguage::Go);
    assert_eq!(output.parsed_to, at);
    assert_eq!(output.complete, at == len);
    rows(&output.tree)
}

fn single_rounds(job: &mut GoUnitParseJob, at: usize) -> Result<GoParseStep, ParseError> {
    for _ in 0..4096 {
        let step = job.advance(at, 1)?;
        assert!(step.rounds <= 1);
        if step.output.is_some() {
            return Ok(step);
        }
        assert_eq!((step.rounds, step.output_work), (1, 0));
    }
    panic!("Go job did not reach cutoff {at}");
}

#[test]
fn cold_and_resumed_exact_stages_match_pinned_go() {
    for row in fixtures().filter(|row| row["stages"].is_array()) {
        let source = units(&row["units"]);
        let strict = row["strict"].as_bool().unwrap();
        let language = go_language().configure(Some(strict), None);
        let mut resumed = language.parse_job_utf16(source.clone());
        let mut closed = false;
        for stage in row["stages"].as_array().unwrap() {
            let at = position(&stage[0]);
            let expected = &stage[1];
            let mut cold = language.parse_job_utf16(source.clone());
            let step = cold.advance(at, 4096);
            let actual = step.map_or_else(error_row, |step| snapshot(step, at, source.len()));
            assert_eq!(
                &actual, expected,
                "cold at {at}: {} strict={strict}",
                row["name"]
            );
            if closed {
                continue;
            }
            let step = single_rounds(&mut resumed, at);
            let staged_error = step.is_err();
            let actual = step.map_or_else(error_row, |step| snapshot(step, at, source.len()));
            assert_eq!(
                &actual, expected,
                "resumed at {at}: {} strict={strict}",
                row["name"]
            );
            if staged_error {
                // A stage can fail without consuming the live frontier.
                // A live error closes it and no further output is possible.
                match resumed.advance(at, 0) {
                    Ok(step) => {
                        assert_eq!((step.rounds, step.output_work), (0, 0));
                        assert!(step.output.is_none());
                        closed = true;
                    }
                    Err(error) => assert_eq!(error_row(error), actual),
                }
            } else if at < source.len() {
                let repeated = resumed.advance(at, 0).unwrap();
                assert_eq!(repeated.rounds, 0);
                assert_eq!(snapshot(repeated, at, source.len()), actual);
            }
        }
        let expected = &row["stages"].as_array().unwrap().last().unwrap()[1];
        assert_eq!(
            language
                .parse_utf16(&source)
                .map_or_else(error_row, |tree| rows(&tree)),
            *expected
        );
    }
}

#[test]
fn rebind_keeps_live_semicolon_context_and_verifies_unread_units() {
    for row in fixtures().filter(|row| row["name"] == "edit") {
        let before = units(&row["before"]);
        let after = units(&row["after"]);
        let stop = position(&row["stop"]);
        let slash = position(&row["slash"]);
        let tail = position(&row["tail"]);
        let strict = row["strict"].as_bool().unwrap();
        let marker = NodeProp::new();
        let language = go_language()
            .configure(Some(strict), None)
            .with_node_props(&[marker.add(|node| (node.name() == "SourceFile").then_some(7))]);
        let mut job = language.parse_job_utf16(before.clone());
        let step = job.advance(stop, 4096).unwrap();
        let prefix_rounds = step.rounds;
        let prefix = step.output.unwrap().tree;
        assert_eq!(rows(&prefix), row["prefix"]);
        assert_eq!(prefix.root().node_type().unwrap().prop(&marker), Some(&7));
        assert!(prefix_rounds > 0);

        let mut wrong = after.clone();
        // The claimed unchanged prefix differs in one half of a pair.
        wrong[slash + 4] = 0xd800;
        assert!(!job.rebind_unread_tail(wrong, tail));
        assert!(job.rebind_unread_tail(after.clone(), tail));
        let step = job.advance(usize::MAX, 4096).unwrap();
        let cold = language
            .parse_job_utf16(after.clone())
            .advance(after.len(), 4096)
            .unwrap();
        assert!(step.rounds < cold.rounds);
        assert_eq!(prefix_rounds + step.rounds, cold.rounds);
        assert_eq!(snapshot(step, after.len(), after.len()), row["complete"]);
        assert_eq!(snapshot(cold, after.len(), after.len()), row["complete"]);
        assert_eq!(rows(&prefix), row["prefix"]);
        assert!(!job.rebind_unread_tail(after, tail));

        let mut job = language.parse_job_utf16(before.clone());
        let stage = job.advance(slash - 1, 4096).unwrap().output.unwrap();
        assert_eq!(stage.tree.root().range().end, slash);
        let mut changed = before.clone();
        changed[slash + 1] = b'*'.into();
        assert!(!job.rebind_unread_tail(changed, slash + 1));
        let step = job.advance(before.len(), 4096).unwrap();
        assert_eq!(
            snapshot(step, before.len(), before.len()),
            rows(&language.parse_utf16(&before).unwrap())
        );
    }
}

#[test]
fn repeated_repairs_finish_with_the_pinned_tree_or_strict_error() {
    for row in fixtures().filter(|row| row["name"] == "repeated broken type arguments") {
        let units = units(&row["units"]);
        let language = go_language().configure(row["strict"].as_bool(), None);
        let source = String::from_utf16(&units).unwrap();
        let expected = &row["stages"][0][1];
        assert_eq!(
            language.parse(&source).map_or_else(error_row, |t| rows(&t)),
            *expected
        );
        let mut job = language.parse_job_utf16(units.clone());
        let parsed = single_rounds(&mut job, units.len());
        assert_eq!(
            parsed.map_or_else(error_row, |s| snapshot(s, units.len(), units.len())),
            *expected
        );
        let closed = job.advance(units.len(), 1).unwrap();
        assert_eq!((closed.rounds, closed.output_work), (0, 0));
        assert!(closed.output.is_none());
    }
}
