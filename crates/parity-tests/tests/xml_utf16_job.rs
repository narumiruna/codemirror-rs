use codemirror_rs::{
    language::{
        lezer::{NodeProp, ParseError, SyntaxTree},
        xml::{XmlParseStep, XmlUnitParseJob},
    },
    language_data::{NativeLanguage, xml_language},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/xml_utf16_job.jsonl")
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

fn error_row(error: &ParseError) -> Value {
    match error {
        ParseError::UnexpectedToken { offset, .. } => json!({"offset": offset}),
        _ => panic!("unexpected XML job error: {error}"),
    }
}

fn snapshot(step: &XmlParseStep, at: usize, len: usize) -> Value {
    let output = step.output.as_ref().expect("cutoff reached");
    if at < len {
        assert!(step.output_work > 0);
    }
    assert_eq!(output.language(), NativeLanguage::Xml);
    assert_eq!(output.parsed_to, at);
    assert_eq!(output.complete, at == len);
    rows(&output.tree)
}

fn single_rounds(
    job: &mut XmlUnitParseJob,
    at: usize,
    rounds: &mut usize,
) -> Result<XmlParseStep, ParseError> {
    for _ in 0..4096 {
        let step = job.advance(at, 1)?;
        assert!(step.rounds <= 1);
        *rounds += step.rounds;
        if step.output.is_some() {
            return Ok(step);
        }
        assert_eq!((step.rounds, step.output_work), (1, 0));
    }
    panic!("XML job did not reach cutoff {at}");
}

#[test]
fn cold_and_resumed_cutoffs_match_pinned_unit_rows_and_strict_offsets() {
    for row in fixtures().filter(|row| row["stages"].is_array()) {
        let source = units(&row["units"]);
        let len = source.len();
        let strict = row["strict"].as_bool().unwrap();
        let language = xml_language().configure(Some(strict), None);
        let raw = language.parse_utf16(&source);
        let mut resumed = language.parse_job_utf16(source.clone());
        let idle = resumed.advance(0, 0).unwrap();
        assert_eq!((idle.rounds, idle.output_work), (0, 0));
        assert!(idle.output.is_none());
        let mut rounds = 0;
        for stage in row["stages"].as_array().unwrap() {
            let at = position(&stage[0]);
            let cold = language.parse_job_utf16(source.clone()).advance(at, 4096);
            let warm = single_rounds(&mut resumed, at, &mut rounds);
            for (kind, result) in [("cold", &cold), ("resumed", &warm)] {
                let actual = result
                    .as_ref()
                    .map_or_else(error_row, |step| snapshot(step, at, len));
                assert_eq!(
                    actual, stage[1],
                    "{kind} at {at}: {} strict={strict}",
                    row["name"]
                );
                if at == len {
                    assert_eq!(result.as_ref().err(), raw.as_ref().err());
                    assert_eq!(actual, raw.as_ref().map_or_else(error_row, rows));
                }
            }
            if at < len {
                let cached = resumed.advance(at, 0).unwrap();
                assert_eq!(cached.rounds, 0);
                assert_eq!(snapshot(&cached, at, len), stage[1]);
            } else if let Ok(cold) = cold {
                assert_eq!(rounds, cold.rounds);
            }
        }
        let done = resumed.advance(usize::MAX, 1).unwrap();
        assert_eq!((done.rounds, done.output_work), (0, 0));
        assert!(done.output.is_none());
    }
}

#[test]
fn rebind_unread_tail_retains_tag_context_and_configured_rows() {
    for row in fixtures().filter(|row| row["name"] == "edit") {
        let before = units(&row["before"]);
        let after = units(&row["after"]);
        let stop = position(&row["stop"]);
        let tail = position(&row["tail"]);
        let marker = NodeProp::new();
        let language = xml_language()
            .configure(Some(row["strict"].as_bool().unwrap()), None)
            .with_node_props(&[marker.add(|node| node.is_top().then_some(7))]);
        let mut job = language.parse_job_utf16(before.clone());
        let prefix = job.advance(stop, 4096).unwrap();
        assert!(prefix.rounds > 0);
        assert_eq!(snapshot(&prefix, stop, before.len()), row["prefix"]);
        let retained = &prefix.output.as_ref().unwrap().tree;
        assert_eq!(retained.root().prop(&marker), Some(&7));

        let mut wrong = after.clone();
        let lone = wrong.iter_mut().find(|unit| **unit == 0xd800).unwrap();
        *lone = 0xd801; // Same lossy decoding, different original unit in the prefix.
        assert!(!job.rebind_unread_tail(wrong, tail));
        assert!(!job.rebind_unread_tail(after[..tail].to_vec(), tail));
        assert!(job.rebind_unread_tail(after.clone(), tail));

        let resumed = job.advance(usize::MAX, 4096).unwrap();
        let cold = language
            .parse_job_utf16(after.clone())
            .advance(after.len(), 4096)
            .unwrap();
        assert_eq!(prefix.rounds + resumed.rounds, cold.rounds);
        assert_eq!(
            snapshot(&resumed, after.len(), after.len()),
            row["complete"]
        );
        assert_eq!(snapshot(&cold, after.len(), after.len()), row["complete"]);
        assert_eq!(
            rows(&language.parse_utf16(&after).unwrap()),
            row["complete"]
        );
        assert_eq!(resumed.output.unwrap().tree.root().prop(&marker), Some(&7));
        assert_eq!(rows(retained), row["prefix"]);
        assert!(!job.rebind_unread_tail(after, tail));
    }
}

#[test]
fn rebind_refuses_tag_lookahead_and_observed_eof() {
    let language = xml_language().configure(Some(true), None);
    let head = "<r><😀>x";
    let close = head.encode_utf16().count();
    let before: Vec<_> = format!("{head}</😀></r><tail/>").encode_utf16().collect();
    let mut job = language.parse_job_utf16(before.clone());
    let stage = job.advance(close, 4096).unwrap().output.unwrap();
    assert_eq!(stage.tree.root().range(), 0..close + 2);
    assert_eq!(stage.parsed_to, close);
    assert!(!stage.complete);
    // The staged tree has only the start of the close tag. The tag matcher read its name.
    let low = close + 3;
    let mut changed = before.clone();
    assert_eq!(changed[low], 0xde00);
    changed[low] = 0xdc00;
    assert!(!job.rebind_unread_tail(changed, low));
    let eof = job.advance(before.len(), 4096).unwrap();
    assert_eq!(
        snapshot(&eof, before.len(), before.len()),
        rows(&language.parse_utf16(&before).unwrap())
    );

    let truncated = before[..close + 4].to_vec();
    let mut job = language.parse_job_utf16(truncated.clone());
    let stage = job.advance(close, 4096).unwrap().output.unwrap();
    assert_eq!(stage.tree.root().range(), 0..close + 2);
    // The same matcher read to EOF with no name terminator. Before the scan,
    // this replacement can retain the prefix; after the scan it cannot.
    let mut unscanned = language.parse_job_utf16(truncated.clone());
    assert!(unscanned.rebind_unread_tail(before.clone(), low));
    assert!(!job.rebind_unread_tail(before, low));
    assert_eq!(
        job.advance(usize::MAX, 4096).unwrap_err(),
        language.parse_utf16(&truncated).unwrap_err()
    );
}

#[test]
#[should_panic(expected = "cannot lower an LR unit cutoff")]
fn decreasing_a_cutoff_inside_a_surrogate_pair_is_rejected() {
    let mut job = xml_language().parse_job_utf16("😀".encode_utf16().collect());
    job.advance(1, 0).unwrap();
    job.advance(0, 0).unwrap();
}
