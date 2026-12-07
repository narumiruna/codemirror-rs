use codemirror_languages::{
    language::{
        lezer::SyntaxTree,
        yaml::{YamlDocument, YamlNode},
    },
    language_data::yaml_language,
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn rows(tree: &SyntaxTree) -> Value {
    let mut rows = vec![];
    let mut pending = vec![(0usize, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let r = node.range();
        rows.push(json!([depth, node.name(), r.start, r.end]));
        pending.extend(node.children().rev().map(|n| (depth + 1, n)));
    }
    json!(rows)
}

fn document_rows(doc: &YamlDocument) -> Value {
    fn visit(n: &YamlNode, depth: usize, rows: &mut Vec<Value>) {
        let r = n.range();
        assert!(n.term().is_some(), "unexpected fallback at {r:?}");
        rows.push(json!([depth, n.kind().name(), r.start, r.end]));
        for child in n.children() {
            visit(child, depth + 1, rows);
        }
    }
    let mut rows = vec![];
    visit(doc.root(), 0, &mut rows);
    json!(rows)
}

#[test]
fn recovered_flow_matches_direct_ranged_and_editor_parses() {
    for line in include_str!("fixtures/yaml_nested_flow.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let Some(source) = row["source"].as_str() else {
            continue;
        };
        let doc = YamlDocument::parse(Text::new(source));
        assert_eq!(document_rows(&doc), row["tree"], "{source:?}");
        let units: Vec<_> = source.encode_utf16().collect();
        let lang = yaml_language();
        assert_eq!(
            rows(&lang.parse_utf16(&units).unwrap()),
            row["tree"],
            "{source:?}"
        );
        let at = source.find(',').unwrap();
        let input: Vec<_> = format!("😀{}skip{}!", &source[..at], &source[at..])
            .encode_utf16()
            .collect();
        assert_eq!(
            rows(
                &lang
                    .parse_utf16_ranges(&input, &[2..2 + at, 6 + at..input.len() - 1])
                    .unwrap()
            ),
            row["ranged"],
            "{source:?}"
        );
        let indent: Vec<_> = (0..=source.len())
            .map(|at| doc.indentation(at, Default::default(), Default::default()))
            .collect();
        assert_eq!(json!(indent), row["indent"], "{source:?}");
        let folds: Vec<_> = (1..=doc.text().line_count())
            .map(|i| {
                let r = doc.text().line(i).unwrap().range;
                doc.foldable(r.start, r.end).map(|r| [r.start, r.end])
            })
            .collect();
        assert_eq!(json!(folds), row["folds"], "{source:?}");
    }
}

#[test]
fn fragment_edits_through_recovery_match_the_pin() {
    let prefix = "row: [a, b]\n".repeat(400) + "tail: ";
    let mut doc = YamlDocument::parse(Text::new(prefix.clone() + "[[[x]]]"));
    for line in include_str!("fixtures/yaml_nested_flow.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let Some(tail) = row["tail"].as_str() else {
            continue;
        };
        assert_eq!(doc.text().slice(prefix.len()..doc.text().len()), Some(tail));
        let at = prefix.len();
        let change = ChangeSet::single(Change::new(
            at..at + tail.len(),
            row["insert"].as_str().unwrap(),
        ))
        .unwrap();
        doc = doc.reparse(&change).unwrap();
        let hash = serde_json::to_vec(&document_rows(&doc))
            .unwrap()
            .into_iter()
            .fold(0xcbf29ce484222325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
            });
        assert_eq!(format!("{hash:016x}"), row["hash"], "{row}");
        if !doc.is_recovered() {
            assert!(doc.reuse_stats().nodes_reused > 0);
        }
    }
}
