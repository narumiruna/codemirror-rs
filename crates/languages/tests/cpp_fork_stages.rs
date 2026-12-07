use codemirror_languages::{
    language::lezer::{ParseError, SyntaxTree},
    language_data::cpp_language,
};

fn digest(tree: &SyntaxTree) -> [u32; 2] {
    let mut stack = vec![(0, tree.root())];
    let mut result = [0, 2166136261];
    while let Some((d, node)) = stack.pop() {
        result[0] += 1;
        for w in [
            d,
            u32::from(node.term()),
            node.range().start as u32,
            node.range().end as u32,
            u32::from(node.is_packed()),
        ] {
            result[1] = (result[1] ^ w).wrapping_mul(16777619);
        }
        stack.extend(node.children().rev().map(|child| (d + 1, child)));
    }
    result
}

#[test]
fn forked_template_declarations_match_strict_staged_and_complete_parses() {
    let parser = cpp_language();
    let strict = parser.configure(Some(true), None);
    for (i, line) in include_str!("fixtures/cpp_fork_stages.jsonl")
        .lines()
        .enumerate()
    {
        let (doc, err, cutoff, partial, full): (String, Option<usize>, usize, [u32; 2], [u32; 2]) =
            serde_json::from_str(line).unwrap();
        let units: Vec<_> = doc.encode_utf16().collect();
        let actual = match strict.parse_utf16(&units) {
            Ok(_) => None,
            Err(ParseError::UnexpectedToken { offset, .. }) => Some(offset),
            Err(e) => panic!("case {i}: {e}"),
        };
        assert_eq!(actual, err, "strict case {i}");
        let mut job = parser.parse_job_utf16(units.clone());
        let tree = job
            .advance(cutoff, usize::MAX)
            .unwrap()
            .output
            .unwrap()
            .tree;
        assert_eq!(digest(&tree), partial, "case {i}: staged at {cutoff}");
        assert_eq!(
            digest(&parser.parse_utf16(&units).unwrap()),
            full,
            "complete case {i}"
        );
    }
}
