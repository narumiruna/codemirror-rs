use codemirror_languages::{
    language::{
        TemplateBaseOverlay, UnitMountParser,
        jinja::jinja_language,
        lezer::SyntaxTree,
        liquid::liquid_language,
        php::{PhpTop, php_language},
    },
    language_data::json_language,
};
use serde_json::{Value, json};

fn rows(tree: &SyntaxTree) -> Vec<Value> {
    let mut rows = vec![];
    let mut stack = vec![tree.root()];
    while let Some(n) = stack.pop() {
        rows.push(json!([n.name(), n.range().start, n.range().end]));
        stack.extend(n.children().rev());
    }
    rows
}

#[test]
fn staged_template_and_ranged_json_jobs_match_mixed_stop_at() {
    for line in include_str!("fixtures/template_viewport_ranges.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let doc = row["doc"]
            .as_str()
            .unwrap()
            .encode_utf16()
            .collect::<Vec<_>>();
        let kind = row["kind"].as_str().unwrap();
        // Start with an invalid suffix, then repair it after staging the first
        // token. The remaining cutoffs must agree with cold parses at the pin.
        let mut original = doc.clone();
        *original.last_mut().unwrap() = u16::from(b'!');
        let mut job = match kind {
            "jinja" => jinja_language().parse_job_utf16(original),
            "liquid" => liquid_language().parse_job_utf16(original),
            _ => php_language()
                .configure((kind == "php-program").then_some(PhpTop::Program), None)
                .parse_job_utf16(original),
        };
        let base = UnitMountParser::json(json_language());
        let mixed = match kind {
            "jinja" => jinja_language().with_base_parser(base).mixed_parser(),
            "liquid" => liquid_language().with_base_parser(base).mixed_parser(),
            _ => php_language()
                .configure((kind == "php-program").then_some(PhpTop::Program), None)
                .with_base_parser(base)
                .mixed_parser(),
        };
        for at in 0..=doc.len() {
            let stops = row["stops"].as_array().unwrap();
            let expected =
                &stops[stops.partition_point(|s| s[0].as_u64().unwrap() <= at as u64) - 1][1];
            if at == 1 {
                assert!(job.rebind_unread_tail(doc.clone(), doc.len() - 1));
            }
            let out = (0..256)
                .find_map(|_| job.advance(at, 1).unwrap().output)
                .expect("short template must reach cutoff");
            let ranges = TemplateBaseOverlay::ranges_for_prefix(&out).unwrap();
            assert_eq!(json!(rows(&out.tree)), expected["outer"], "{kind} {at}");
            assert_eq!(
                json!(ranges.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>()),
                expected["ranges"],
                "{kind} {at}"
            );
            let body = if let Some(first) = ranges.first() {
                let mut child = json_language()
                    .parse_job_utf16_ranges(doc.clone(), &ranges)
                    .unwrap();
                rows(
                    &child
                        .advance(at - first.start, usize::MAX)
                        .unwrap()
                        .output
                        .unwrap()
                        .tree,
                )
            } else {
                vec![]
            };
            assert_eq!(json!(body), expected["body"], "{kind} {at}");
            let mut worker = mixed.start_utf16(doc.clone(), at);
            let layers = (0..256).find_map(|_| worker.advance(1).unwrap()).unwrap();
            assert_eq!(
                json!(rows(&layers[0].tree)),
                expected["outer"],
                "{kind} {at}"
            );
            assert_eq!(layers.len(), 1 + usize::from(!ranges.is_empty()));
            if let Some(layer) = layers.get(1) {
                assert_eq!(layer.included, ranges);
                assert_eq!(json!(rows(&layer.tree)), expected["body"], "{kind} {at}");
            }
        }
    }
}
