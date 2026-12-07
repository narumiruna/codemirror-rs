use codemirror_rs::{
    language::{
        lezer::{NodeProp, ParseError, SyntaxTree},
        yaml::{YamlParseStep, YamlUnitParseJob},
    },
    language_data::{NativeLanguage, yaml_language},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/yaml_utf16_job.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn position(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn rows(tree: &SyntaxTree) -> Value {
    assert!(!tree.has_incremental_state());
    let types = tree.configured_node_types().unwrap();
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        assert!(std::ptr::eq(
            node.node_type().unwrap(),
            types.get(node.term()).unwrap()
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
        _ => panic!("unexpected YAML job error: {error}"),
    }
}

fn snapshot(step: YamlParseStep, at: usize, len: usize) -> Value {
    let output = step.output.expect("cutoff reached");
    assert!(step.output_work > 0);
    assert_eq!(output.language(), NativeLanguage::Yaml);
    assert_eq!(output.parsed_to, at);
    assert_eq!(output.complete, at == len);
    rows(&output.tree)
}

fn single_rounds(job: &mut YamlUnitParseJob, at: usize) -> Result<YamlParseStep, ParseError> {
    for _ in 0..4096 {
        let step = job.advance(at, 1)?;
        assert!(step.rounds <= 1);
        if step.output.is_some() {
            return Ok(step);
        }
        assert_eq!((step.rounds, step.output_work), (1, 0));
    }
    panic!("YAML job did not reach cutoff {at}");
}

#[test]
fn cold_and_resumed_yaml_stages_match_pinned_unit_offsets() {
    for row in fixtures().filter(|row| row["stages"].is_array()) {
        let source = units(&row["units"]);
        let len = source.len();
        let strict = row["strict"].as_bool().unwrap();
        let language = yaml_language().configure(Some(strict), None);
        let mut resumed = language.parse_job_utf16(source.clone());
        let idle = resumed.advance(0, 0).unwrap();
        assert_eq!((idle.rounds, idle.output_work), (0, 0));
        assert!(idle.output.is_none());
        let raw = language.parse_utf16(&source);
        let mut live = true;
        for stage in row["stages"].as_array().unwrap() {
            let at = position(&stage[0]);
            let cold = language.parse_job_utf16(source.clone()).advance(at, 4096);
            if at == len {
                assert_eq!(cold.as_ref().err(), raw.as_ref().err());
            }
            let actual = cold.map_or_else(error_row, |step| snapshot(step, at, len));
            assert_eq!(
                actual, stage[1],
                "cold at {at}: {} strict={strict}",
                row["name"]
            );
            if live {
                let result = single_rounds(&mut resumed, at);
                let failed = result.is_err();
                let actual = result.map_or_else(error_row, |step| snapshot(step, at, len));
                assert_eq!(
                    actual, stage[1],
                    "resumed at {at}: {} strict={strict}",
                    row["name"]
                );
                if at < len {
                    match resumed.advance(at, 0) {
                        Ok(step) if failed => {
                            assert_eq!((step.rounds, step.output_work), (0, 0));
                            assert!(step.output.is_none());
                            live = false;
                        }
                        Ok(step) => {
                            assert_eq!(step.rounds, 0);
                            assert_eq!(snapshot(step, at, len), actual);
                        }
                        Err(error) => {
                            assert!(failed);
                            assert_eq!(error_row(error), actual);
                        }
                    }
                }
            }
        }
        let eof = &row["stages"].as_array().unwrap().last().unwrap()[1];
        assert_eq!(raw.map_or_else(error_row, |tree| rows(&tree)), *eof);
        let done = resumed.advance(usize::MAX, 1).unwrap();
        assert!(done.output.is_none());
        assert_eq!((done.rounds, done.output_work), (0, 0));
    }
}

#[test]
fn rebind_preserves_live_indent_context_and_compares_exact_units() {
    for row in fixtures().filter(|row| row["name"] == "edit") {
        let before = units(&row["before"]);
        let after = units(&row["after"]);
        let stop = position(&row["stop"]);
        let tail = position(&row["tail"]);
        let strict = row["strict"].as_bool().unwrap();
        let marker = NodeProp::new();
        let language = yaml_language()
            .configure(Some(strict), None)
            .with_node_props(&[marker.add(|node| node.is_top().then_some(7))]);
        let mut job = language.parse_job_utf16(before.clone());
        let prefix = job.advance(stop, 4096).unwrap();
        let rounds = prefix.rounds;
        assert!(rounds > 0);
        let prefix = prefix.output.unwrap();
        assert_eq!(prefix.parsed_to, stop);
        assert!(!prefix.complete);
        assert_eq!(prefix.tree.root().prop(&marker), Some(&7));
        assert_eq!(rows(&prefix.tree), row["prefix"]);

        let mut wrong = after.clone();
        assert_eq!(wrong[stop], 0xde00);
        wrong[stop] = 0xdc00;
        assert!(!job.rebind_unread_tail(wrong, tail));
        let mut wrong = after.clone();
        assert_eq!(wrong[stop + 1], 0xd800);
        wrong[stop + 1] = 0xd801; // Same lossy decoding, different input unit.
        assert!(!job.rebind_unread_tail(wrong, tail));
        // This is a cutoff, not a finished parse. The pinned tokenizer read
        // past the cutoff, but not through the final line or the old EOF.
        let read_to = position(&row["readTo"]);
        assert!(stop < read_to && read_to < tail);
        let mut append_job = language.parse_job_utf16(before.clone());
        append_job.advance(stop, 4096).unwrap();
        let mut appended = before.clone();
        appended.push(u16::from(b'\n'));
        let len = appended.len();
        assert!(append_job.rebind_unread_tail(appended.clone(), before.len()));
        let step = append_job.advance(len, 4096).unwrap();
        assert_eq!(snapshot(step, len, len), row["appended"]);
        appended.push(u16::from(b'\n'));
        assert!(!append_job.rebind_unread_tail(appended, len));
        assert!(!job.rebind_unread_tail(after[..tail].to_vec(), tail));
        let mut oversized = after.clone();
        oversized.resize((1 << 20) + 1, u16::from(b' '));
        assert!(!job.rebind_unread_tail(oversized, tail));
        assert!(job.rebind_unread_tail(after.clone(), tail));
        let step = job.advance(usize::MAX, 4096).unwrap();
        let cold = language
            .parse_job_utf16(after.clone())
            .advance(after.len(), 4096)
            .unwrap();
        assert_eq!(rounds + step.rounds, cold.rounds);
        assert_eq!(snapshot(step, after.len(), after.len()), row["complete"]);
        assert_eq!(
            rows(&language.parse_utf16(&after).unwrap()),
            row["complete"]
        );
        assert_eq!(rows(&prefix.tree), row["prefix"]);
        assert!(!job.rebind_unread_tail(after, tail));
    }
}

#[test]
fn rebind_checks_lookahead_beyond_the_staged_tree_and_rejects_observed_eof() {
    let language = yaml_language().configure(Some(true), None);
    let key = "[\"😀\", x]";
    let before: Vec<_> = format!("{key}: old\ntail: yes\n").encode_utf16().collect();
    let mut job = language.parse_job_utf16(before.clone());
    let stage = job.advance(0, 4096).unwrap().output.unwrap();
    assert!(!stage.complete);
    assert_eq!(stage.tree.root().range(), 0..1);
    // The block map scanner looked ahead through the key to the colon.
    let low_half = 3;
    let mut changed = before.clone();
    assert_eq!(changed[low_half], 0xde00);
    changed[low_half] = 0xdc00;
    assert!(!job.rebind_unread_tail(changed, low_half));
    let result = job.advance(before.len(), 4096).unwrap();
    assert_eq!(
        snapshot(result, before.len(), before.len()),
        rows(&language.parse_utf16(&before).unwrap())
    );

    let before: Vec<_> = format!("{key}   ").encode_utf16().collect();
    let mut job = language.parse_job_utf16(before.clone());
    let stage = job.advance(0, 4096).unwrap().output.unwrap();
    assert!(!stage.complete);
    assert_eq!(stage.tree.root().range(), 0..1);
    // Lookahead through the spaces found EOF, not a map key separator.
    let prefix = before.len() - 1;
    let mut changed = before.clone();
    changed.splice(prefix.., ": new\n".encode_utf16());
    assert!(!job.rebind_unread_tail(changed, prefix));
    let result = job.advance(before.len(), 4096).unwrap();
    assert_eq!(
        snapshot(result, before.len(), before.len()),
        rows(&language.parse_utf16(&before).unwrap())
    );
}

#[test]
#[should_panic(expected = "cannot lower an LR unit cutoff")]
fn unit_job_rejects_a_decreasing_cutoff_inside_a_surrogate_pair() {
    let mut job = yaml_language().parse_job_utf16("😀".encode_utf16().collect());
    job.advance(1, 0).unwrap();
    job.advance(0, 0).unwrap();
}

#[test]
fn checked_unit_limit_rejects_before_starting_and_does_not_reopen() {
    let source = vec![0xd800; (1 << 20) + 1];
    for strict in [false, true] {
        let language = yaml_language().configure(Some(strict), None);
        let mut job = language.parse_job_utf16(source.clone());
        assert!(!job.rebind_unread_tail(vec![0xd800], 0));
        assert_eq!(
            job.advance(0, 0).unwrap_err(),
            ParseError::LimitExceeded { offset: 0 }
        );
        let step = job.advance(usize::MAX, 1).unwrap();
        assert_eq!((step.rounds, step.output_work), (0, 0));
        assert!(step.output.is_none());
    }
}

#[test]
fn owned_and_raw_yaml_share_the_engine_at_deep_nesting() {
    let source: Vec<_> = format!("a: {}0{}", "[".repeat(3000), "]".repeat(3000))
        .encode_utf16()
        .collect();
    for strict in [false, true] {
        let language = yaml_language().configure(Some(strict), None);
        let raw = language.parse_utf16(&source);
        let mut job = language.parse_job_utf16(source.clone());
        let step = job.advance(source.len(), source.len() + 1);
        match raw {
            Ok(tree) => assert_eq!(
                snapshot(step.unwrap(), source.len(), source.len()),
                rows(&tree)
            ),
            Err(error) => {
                assert_eq!(step.unwrap_err(), error);
                let exhausted = job.advance(source.len(), 1).unwrap();
                assert_eq!((exhausted.rounds, exhausted.output_work), (0, 0));
                assert!(exhausted.output.is_none());
            }
        }
    }
}
