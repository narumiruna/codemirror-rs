use codemirror_rs::{
    Text,
    language::{
        lezer::{ParseError, SyntaxTree},
        xml::XmlDocument,
        yaml::frontmatter_language::utf16::YamlUnitFrontmatter,
    },
    language_data::xml_language,
};
use serde_json::{Value, json};
use std::ops::Range;

struct Digest {
    count: usize,
    errors: usize,
    hash: u32,
}
impl Digest {
    fn new() -> Self {
        Self {
            count: 0,
            errors: 0,
            hash: 2166136261,
        }
    }
    fn node(&mut self, depth: usize, name: &str, r: Range<usize>) {
        self.count += 1;
        self.errors += usize::from(name == "⚠");
        for byte in format!("{depth}:{name}:{}:{};", r.start, r.end).bytes() {
            self.hash = (self.hash ^ u32::from(byte)).wrapping_mul(16777619);
        }
    }
    fn finish(self) -> Value {
        json!([self.count, self.errors, self.hash])
    }
}
fn layout(tree: &SyntaxTree) -> Value {
    let mut digest = Digest::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        digest.node(depth, node.name(), node.range());
        pending.extend(node.children().rev().map(|c| (depth + 1, c)));
    }
    digest.finish()
}
fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/xml_recovery_sweep.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
}

#[test]
fn recovered_tree_and_strict_diagnostic_follow_the_editor_stack_cut() {
    for row in fixtures().filter(|r| r["parts"].is_array() && r["blocker"].is_null()) {
        assert_recovery(row);
    }
}

#[test]
fn deep_malformed_recovery_keeps_cold_flattening() {
    assert_recovery(
        fixtures()
            .find(|r| r["blocker"] == "deep-recovery-packing")
            .unwrap(),
    );
}

fn assert_recovery(row: Value) {
    let p = &row["parts"];
    let s = |i: usize| p[i].as_str().unwrap();
    let n = |i: usize| p[i].as_u64().unwrap() as usize;
    let source = format!("{}{}{}{}", s(0), s(1).repeat(n(2)), s(3), s(4).repeat(n(5)));
    let units: Vec<u16> = source.encode_utf16().collect();
    let xml = xml_language();
    let strict = xml.configure(Some(true), None);
    for result in [strict.parse(&source), strict.parse_utf16(&units)] {
        let error = result.err().map(|e| match e {
            ParseError::UnexpectedToken { offset, .. } => offset,
            e => panic!("{p}: {e:?}"),
        });
        assert_eq!(json!(error), row["error"], "{p}");
    }
    for tree in [
        xml.parse(&source).unwrap(),
        xml.parse_utf16(&units).unwrap(),
    ] {
        assert_eq!(layout(&tree), row["layout"], "{p}");
    }
    if !row["stages"].as_array().unwrap().is_empty() {
        let mut job = xml.parse_job_utf16(units.clone());
        for stage in row["stages"].as_array().unwrap() {
            let at = stage[0].as_u64().unwrap() as usize;
            let prefix = job.advance(at, usize::MAX).unwrap().output.unwrap();
            assert_eq!(layout(&prefix.tree), stage[1], "{p}: cutoff {at}");
        }
        let output = job
            .advance(units.len(), usize::MAX)
            .unwrap()
            .output
            .unwrap();
        assert_eq!(layout(&output.tree), row["layout"], "resumed {p}");
    }
    let doc = XmlDocument::parse(Text::new(source));
    let mut digest = Digest::new();
    let mut pending = vec![(0, doc.root())];
    while let Some((depth, node)) = pending.pop() {
        digest.node(depth, node.kind().name(), node.range());
        pending.extend(node.children().rev().map(|c| (depth + 1, c)));
    }
    assert_eq!(digest.finish(), row["layout"], "document {p}");
}

#[test]
fn disjoint_xml_frontmatter_body_keeps_host_ranges_across_every_split() {
    for row in fixtures().filter(|r| r["body"].is_string()) {
        let (head, gap, body) = (
            row["head"].as_str().unwrap(),
            row["gap"].as_str().unwrap(),
            row["body"].as_str().unwrap(),
        );
        for (i, expected) in (1..body.len()).zip(row["layouts"].as_array().unwrap()) {
            let source: Vec<u16> = format!("{head}{}{gap}{}", &body[..i], &body[i..])
                .encode_utf16()
                .collect();
            let end = head.len() + i;
            let parsed = YamlUnitFrontmatter::parse_ranges(
                &source,
                &[2..end, end + gap.len()..source.len()],
                |s, r| xml_language().parse_utf16_ranges(s, r),
            )
            .unwrap();
            let m = parsed.body.unwrap();
            assert_eq!(
                json!([m.range.start, m.range.end, layout(&m.tree)]),
                *expected,
                "{body:?} at {i}"
            );
        }
    }
}
