use std::ops::Range;

use codemirror_syntax::{ParseError, SyntaxTree, javascript};

fn rows(tree: &SyntaxTree) -> String {
    let mut out = Vec::new();
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        let range = node.range();
        out.push(format!(
            "{depth}:{}:{}:{}",
            node.term(),
            range.start,
            range.end
        ));
        stack.extend(node.children().rev().map(|node| (depth + 1, node)));
    }
    out.join(",")
}

#[test]
fn disjoint_script_jobs_match_pinned_cutoffs_and_eof_one_round_at_a_time() {
    let mut staged = None;
    for (index, line) in include_str!("fixtures/lr_range_session.tsv")
        .lines()
        .enumerate()
    {
        let [dialect, strict, units, ranges, stop, expected]: [&str; 6] =
            line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let units: Vec<u16> = units
            .split(',')
            .map(|u| u16::from_str_radix(u, 16).unwrap())
            .collect();
        let ranges: Vec<Range<usize>> = ranges
            .split(',')
            .map(|r| {
                let (from, to) = r.split_once(':').unwrap();
                from.parse().unwrap()..to.parse().unwrap()
            })
            .collect();
        let stop = stop.parse().unwrap();
        let end = ranges.last().unwrap().end - ranges[0].start;
        // The oracle uses separate stopped and full parses. Resume the same
        // native frontier for the full row after checking the staged tree.
        let key = line.rsplitn(3, '\t').last().unwrap();
        let mut job = if let Some((previous_key, session)) = staged.take() {
            assert_eq!(key, previous_key);
            assert_eq!(stop, end);
            session
        } else {
            javascript::script_unit_range_session(
                dialect.contains("ts"),
                dialect.contains("jsx"),
                units.clone(),
                &ranges,
                strict == "1",
            )
            .unwrap()
        };
        assert!(!job.rebind_unread_unit_tail(units, 0));
        assert!(job.advance(stop, 0).unwrap().output.is_none());
        let actual = loop {
            match job.advance(stop, 1) {
                Ok(step) => {
                    assert!(step.rounds <= 1);
                    if let Some((tree, complete)) = step.output {
                        assert_eq!(complete, stop == end);
                        break rows(&tree);
                    }
                    assert_eq!(step.rounds, 1);
                }
                Err(ParseError::UnexpectedToken { offset, .. }) => break format!("error:{offset}"),
                Err(error) => panic!("fixture {index}: {error}"),
            }
        };
        assert_eq!(actual, expected, "fixture {index}");
        if stop < end {
            staged = Some((key, job));
        }
    }
    assert!(staged.is_none());
}

#[test]
fn an_append_reuses_only_a_frontier_before_the_observed_end() {
    let before = "let x = 1; let y = 2; ";
    let after: Vec<_> = (before.to_owned() + "let z = 3;").encode_utf16().collect();
    for strict in [false, true] {
        let mut job =
            javascript::script_unit_session(false, false, before.encode_utf16().collect(), strict)
                .unwrap();
        assert!(job.advance(before.len(), 1).unwrap().output.is_none());
        let position = job.position().unwrap();
        assert!(position > 0);
        assert!(job.rebind_unread_unit_tail(after.clone(), before.len()));
        assert_eq!(job.position(), Some(position));
        let (tree, complete) = job
            .advance(after.len(), usize::MAX)
            .unwrap()
            .output
            .unwrap();
        assert!(complete);
        let expected = include_str!("fixtures/lr_range_session.tsv")
            .lines()
            .find_map(|line| {
                let [_, mode, _, ranges, _, expected]: [&str; 6] =
                    line.split('\t').collect::<Vec<_>>().try_into().unwrap();
                (!ranges.contains(',') && (mode == "1") == strict).then_some(expected)
            })
            .unwrap();
        assert_eq!(rows(&tree), expected);

        let mut edge =
            javascript::script_unit_session(false, false, vec![u16::from(b'x')], strict).unwrap();
        assert!(edge.advance(1, 1).unwrap().output.is_none());
        assert!(!edge.rebind_unread_unit_tail(vec![120, 121], 1));
    }
}

#[test]
fn specialization_work_ignores_unread_gaps_inside_a_keyword() {
    let first_round_work = |gap| {
        let text = format!("co{}nst x = 3;", "?".repeat(gap));
        let ranges = [0..2, 2 + gap..text.len()];
        let mut job = javascript::script_unit_range_session(
            false,
            false,
            text.encode_utf16().collect(),
            &ranges,
            true,
        )
        .unwrap();
        let (_, _, before) = job.frontier().unwrap();
        assert!(job.advance(text.len(), 1).unwrap().output.is_none());
        let (pos, _, remaining) = job.frontier().unwrap();
        assert_eq!(pos, gap + 5);
        before - remaining
    };
    assert_eq!(first_round_work(2), first_round_work(2000));
}

#[test]
fn mounted_job_validates_absolute_ranges_and_caps_the_whole_source() {
    assert!(matches!(
        javascript::script_unit_range_session(false, false, vec![32; 5], &[1..2, 4..4], true),
        Err(ParseError::InvalidInputRange { offset: 4, end: 4 })
    ));
    assert!(matches!(
        javascript::script_unit_range_session(
            false,
            false,
            vec![32; (1 << 20) + 1],
            &[2..3, 4..5],
            true
        ),
        Err(ParseError::LimitExceeded { offset: 2 })
    ));
}
