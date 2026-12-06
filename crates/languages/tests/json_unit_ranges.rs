use codemirror_languages::{
    language::{
        json::{parse_raw, parse_raw_ranges, parse_raw_utf16_ranges},
        lezer::{NodeProp, ParseError, SyntaxTree},
    },
    language_data::json_language,
};
use codemirror_state::utf16::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn snapshot(tree: &SyntaxTree) -> Value {
    let mut rows = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push(json!([depth, node.name(), range.start, range.end]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

#[test]
fn unit_ranges_match_pinned_json_in_strict_and_recovering_modes() {
    let mut differences = Vec::new();
    for row in include_str!("fixtures/json_unit_ranges.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let ranges: Vec<[usize; 2]> = serde_json::from_value(row["ranges"].clone()).unwrap();
        let ranges = ranges
            .into_iter()
            .map(|[from, to]| from..to)
            .collect::<Vec<_>>();
        let name = row["name"].as_str().unwrap();
        let origin = ranges.first().map_or(0, |range| range.start);
        for (mode, strict) in [("recover", false), ("strict", true)] {
            let result = result_rows(parse_raw_utf16_ranges(&units, &ranges, strict));
            if result != row[mode] {
                differences.push(format!(
                    "{name} {mode}\nRust: {result}\nPin:  {}",
                    row[mode]
                ));
            }
            let handle = json_language().configure(Some(strict), None);
            for stage in row["stages"].as_array().unwrap() {
                let cutoff = stage["cutoff"].as_u64().unwrap() as usize;
                let mut job = handle
                    .parse_job_utf16_ranges(units.clone(), &ranges)
                    .unwrap();
                assert_eq!(job.origin(), origin);
                let result = result_rows(loop {
                    match job.advance(cutoff, 1) {
                        Ok(step) => {
                            assert!(step.rounds <= 1);
                            if let Some(output) = step.output {
                                assert_eq!(output.parsed_to, cutoff, "{name} {mode}");
                                break Ok(output.tree);
                            }
                            assert_eq!(step.rounds, 1, "live job cannot make no progress");
                        }
                        Err(error) => break Err(error),
                    }
                });
                if result != stage[mode] {
                    differences.push(format!(
                        "{name} {mode} at {cutoff}\nRust: {result}\nPin:  {}",
                        stage[mode]
                    ));
                }
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

fn result_rows(result: Result<SyntaxTree, ParseError>) -> Value {
    match result {
        Ok(tree) => snapshot(&tree),
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"error": offset}),
        Err(other) => panic!("unexpected parse error: {other:?}"),
    }
}

#[test]
fn configured_ranged_parse_keeps_the_handle_rows_and_strictness() {
    let selected = NodeProp::new();
    let handle = json_language()
        .configure(Some(true), None)
        .with_node_props(&[selected.add(|row| row.is_top().then_some(true))]);
    let source: Vec<_> = "#![tr~~~u~~~e]#?".encode_utf16().collect();
    let ranges = [2..5, 8..9, 12..14];
    let tree = handle.parse_utf16_ranges(&source, &ranges).unwrap();
    let raw = parse_raw_utf16_ranges(&source, &ranges, true).unwrap();
    assert_eq!(snapshot(&tree), snapshot(&raw));
    assert_eq!(raw.highlight_context(), None);
    assert!(tree.highlight_context().is_some());
    assert_eq!(tree.root().prop(&selected), Some(&true));
    assert!(matches!(
        handle.parse_utf16_ranges(&source, &[2..5, 13..14]),
        Err(ParseError::UnexpectedToken { offset: 3, .. })
    ));
}

#[test]
fn a_ranged_job_retains_its_live_frontier_but_does_not_rebind() {
    let units: Vec<_> = "[tr#ue]".encode_utf16().collect();
    let ranges = [0..3, 4..7];
    let handle = json_language();
    let mut job = handle
        .parse_job_utf16_ranges(units.clone(), &ranges)
        .unwrap();
    let stage = job.advance(3, 100).unwrap().output.unwrap();
    assert!(!stage.complete);
    let old = snapshot(&stage.tree);
    let input = Text::from_lines(&[&units]).unwrap();
    let changes = ChangeSet::of(input.len(), [Change::new(3..4, Text::default())]).unwrap();
    let edited = changes.apply(&input).unwrap();
    assert!(!job.rebind_unread_tail(&edited, changes.desc()));
    let resumed = job.advance(7, 100).unwrap();
    let cold = handle
        .parse_job_utf16_ranges(units, &ranges)
        .unwrap()
        .advance(7, 100)
        .unwrap();
    assert!(resumed.rounds < cold.rounds);
    assert!(job.completed_prefix().is_none());
    assert_eq!(
        snapshot(&resumed.output.unwrap().tree),
        snapshot(&cold.output.unwrap().tree)
    );
    assert_eq!(snapshot(&stage.tree), old);
}

#[test]
fn byte_range_output_projects_the_pinned_unit_tree_without_collapsing_gaps() {
    let extra = NodeProp::new();
    for row in include_str!("fixtures/json_unit_ranges.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let bytes = &row["bytes"];
        if bytes.is_null() {
            continue;
        }
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let source = String::from_utf16(&units).unwrap();
        let ranges: Vec<[usize; 2]> = serde_json::from_value(bytes["ranges"].clone()).unwrap();
        let ranges = ranges
            .into_iter()
            .map(|[from, to]| from..to)
            .collect::<Vec<_>>();
        for (mode, strict) in [("recover", false), ("strict", true)] {
            let raw = parse_raw_ranges(&source, &ranges, strict);
            assert_eq!(result_rows(raw), bytes[mode], "{} {mode}", row["name"]);
            let handle = json_language()
                .configure(Some(strict), None)
                .with_node_props(&[extra.add(|row| row.is_top().then_some(42))]);
            let configured = handle.parse_ranges(&source, &ranges);
            if let Ok(tree) = &configured {
                assert_eq!(tree.root().prop(&extra), Some(&42));
                assert!(tree.root().node_type().unwrap().data_facet().is_some());
            }
            assert_eq!(
                result_rows(configured),
                bytes[mode],
                "{} {mode}",
                row["name"]
            );
        }
    }
    assert_eq!(
        parse_raw_ranges("[😀]", &[0..2, 5..6], false).unwrap_err(),
        ParseError::InvalidInputRange { offset: 0, end: 2 },
    );
    assert_eq!(
        parse_raw_ranges("[😀]", &[0..1, 4..6], true).unwrap_err(),
        ParseError::InvalidInputRange { offset: 4, end: 6 },
    );
}

#[test]
fn whole_byte_parse_projects_the_pinned_deep_tree() {
    let token = format!("\"{}xx\"", "é😀".repeat(339));
    let input = format!("{}{}{}", "[".repeat(2503), token, "]".repeat(2503));
    let mut unit_at = vec![None; input.len() + 1];
    let mut offset = 0;
    for (at, ch) in input.char_indices() {
        unit_at[at] = Some(offset);
        offset += ch.len_utf16();
    }
    unit_at[input.len()] = Some(offset);
    let expected: Vec<_> = include_str!("../../syntax/tests/fixtures/cold_json.tsv")
        .lines()
        .find(|row| row.starts_with("array-2503-1021\t"))
        .unwrap()
        .split('\t')
        .collect();
    assert_eq!(offset, expected[1].parse::<usize>().unwrap());
    for strict in [false, true] {
        let tree = parse_raw(&input, strict).unwrap();
        let mut pending = vec![(0, tree.root())];
        let (mut count, mut hash) = (0, 2_166_136_261_u32);
        while let Some((depth, node)) = pending.pop() {
            let range = node.range();
            let start = unit_at[range.start].unwrap();
            let end = unit_at[range.end].unwrap();
            for word in [
                depth,
                usize::from(node.term()),
                start,
                end,
                node.children().len(),
            ] {
                hash = (hash ^ word as u32).wrapping_mul(16_777_619);
            }
            pending.extend(node.children().rev().map(|child| (depth + 1, child)));
            count += 1;
        }
        assert_eq!(
            count,
            expected[2].parse::<usize>().unwrap(),
            "strict={strict}"
        );
        assert_eq!(format!("{hash:08x}"), expected[3], "strict={strict}");
    }
}

#[test]
fn invalid_ranges_are_checked_without_reading_the_input() {
    let units = [0x5b, 0x30, 0x5d];
    for (ranges, offset, end) in [
        ([0..3, 1..2], 1, 2),
        ([0..2, 2..4], 2, 4),
        ([1..1, std::ops::Range { start: 2, end: 1 }], 2, 1),
    ] {
        for strict in [false, true] {
            assert_eq!(
                parse_raw_utf16_ranges(&units, &ranges, strict).unwrap_err(),
                ParseError::InvalidInputRange { offset, end },
            );
        }
    }
}
