use codemirror_languages::{
    language::{
        lezer::{ParseError, SyntaxTree},
        yaml::frontmatter_language::utf16::FrontmatterUnitJob,
    },
    language_data::yaml_language,
};
use serde_json::{Value, json};

fn rows(tree: &SyntaxTree) -> Vec<Value> {
    let mut result = vec![];
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        result.push(json!([
            depth,
            node.name(),
            node.range().start,
            node.range().end
        ]));
        stack.extend(node.children().rev().map(|n| (depth + 1, n)));
    }
    result
}

#[test]
fn pin_mixed_advance_positions_mounts_and_stops() {
    for line in include_str!("fixtures/yaml_mixed_steps.jsonl").lines() {
        let pin: Value = serde_json::from_str(line).unwrap();
        let units = serde_json::from_value(pin["units"].clone()).unwrap();
        let ranges: Vec<[usize; 2]> = serde_json::from_value(pin["ranges"].clone()).unwrap();
        let ranges = ranges.into_iter().map(|[a, b]| a..b).collect::<Vec<_>>();
        let mut job = FrontmatterUnitJob::new(units, &ranges, |s, r| {
            Ok(Box::new(
                yaml_language()
                    .configure(Some(true), None)
                    .parse_job_utf16_ranges(s.to_vec(), r)?,
            ))
        })
        .unwrap();
        let schedule: Vec<[usize; 2]> = serde_json::from_value(pin["schedule"].clone()).unwrap();
        let mut progress = vec![];
        let mut error = None;
        let mut syntax = None;
        for round in 0..160 {
            progress.push(job.parsed_pos());
            for &[_i, stop] in schedule.iter().filter(|s| s[0] == round) {
                job.stop_at(stop);
            }
            match job.advance() {
                Ok(None) => (),
                Ok(tree) => {
                    syntax = tree;
                    break;
                }
                Err(ParseError::UnexpectedToken { offset, .. }) => {
                    error = Some(offset);
                    break;
                }
                Err(other) => panic!("{other:?}"),
            }
        }
        assert_eq!(json!(error), pin["error"], "{pin}");
        assert_eq!(json!(progress), pin["progress"], "{pin}");
        assert_eq!(
            json!(syntax.as_ref().map(|s| rows(&s.wrapper))),
            pin["outer"],
            "{pin}"
        );
        if let Some(syntax) = syntax {
            let mounts = [("FrontmatterContent", syntax.header), ("Body", syntax.body)]
                .into_iter()
                .filter_map(|(k, m)| {
                    m.map(|m| json!([k, m.range.start, m.range.end, rows(&m.tree)]))
                })
                .collect::<Vec<_>>();
            assert_eq!(json!(mounts), pin["mounts"], "{pin}");
        }
    }
}
