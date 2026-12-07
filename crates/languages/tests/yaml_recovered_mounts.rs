use codemirror_languages::{
    language::yaml::frontmatter_language::utf16::{FrontmatterUnitJob, YamlUnitFrontmatter},
    language_data::yaml_language,
};
use serde_json::{Value, json};

fn signature(tree: &YamlUnitFrontmatter, mounted: bool) -> Value {
    let mut hash = 2166136261u32;
    let mut count = 0;
    let mut pending = vec![(0, tree.wrapper.root(), mounted)];
    while let Some((depth, mut node, mut outer)) = pending.pop() {
        if outer
            && let Some((_, m)) = tree
                .direct_mounts()
                .find(|(name, m)| *name == node.name() && m.range == node.range())
        {
            node = m.tree.root_at(m.range.start).unwrap();
            outer = false;
        }
        for x in [
            depth,
            node.term().into(),
            node.range().start,
            node.range().end,
        ] {
            hash = (hash ^ x as u32).wrapping_mul(16777619);
        }
        count += 1;
        pending.extend(node.children().rev().map(|n| (depth + 1, n, outer)));
    }
    json!([count, hash])
}

fn check(tree: &YamlUnitFrontmatter, pin: &Value) {
    let mounts: Vec<_> = tree
        .direct_mounts()
        .map(|(name, m)| json!([name, m.range.start, m.range.end, m.tree.root().range().end]))
        .collect();
    assert_eq!(json!(mounts), pin["mounts"], "{pin}");
    assert_eq!(signature(tree, false), pin["outer"], "{pin}");
    assert_eq!(signature(tree, true), pin["mixed"], "{pin}");
}

#[test]
fn recovered_holders_and_their_children_match_the_pin() {
    for line in include_str!("fixtures/yaml_recovered_mounts.jsonl").lines() {
        let pin: Value = serde_json::from_str(line).unwrap();
        let count = pin["count"].as_u64().unwrap() as usize;
        let header = pin["header"].as_bool().unwrap();
        let mut source = (if header { "---\nx: ok\n---\n" } else { "" })
            .encode_utf16()
            .collect::<Vec<_>>();
        let unit = "--- [?, value]"
            .encode_utf16()
            .map(|u| if u == 63 { 0xd801 } else { u })
            .collect::<Vec<_>>();
        for i in 0..count {
            if i > 0 {
                source.push(10);
            }
            source.extend_from_slice(&unit);
        }
        let len = source.len();
        let range = 0..len;
        let ranges = std::slice::from_ref(&range);
        if pin["cutoff"].is_null() {
            let direct = YamlUnitFrontmatter::parse_ranges(&source, ranges, |s, r| {
                yaml_language().parse_utf16_ranges(s, r)
            })
            .unwrap();
            check(&direct, &pin);
        }
        let mut job = FrontmatterUnitJob::new(source, ranges, |s, r| {
            Ok(Box::new(
                yaml_language().parse_job_utf16_ranges(s.to_vec(), r)?,
            ))
        })
        .unwrap();
        if let Some(c) = pin["cutoff"].as_u64().filter(|&c| c < len as u64) {
            job.stop_at(c as usize);
        }
        let result = loop {
            if let Some(tree) = job.advance().unwrap() {
                break tree;
            }
        };
        check(&result, &pin);
    }
}
