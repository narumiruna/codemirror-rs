use codemirror_languages::{language::lezer::ParseError, language_data::go_language};

#[test]
fn damaged_declarations_match_strict_offsets_recovery_and_buffer_boundaries() {
    let strict = go_language().configure(Some(true), None);
    for line in include_str!("fixtures/go_recovery_matrix.jsonl")
        .lines()
        .chain(include_str!("fixtures/go_skipped_markers.jsonl").lines())
    {
        let (source, error, count, hash, packed): (String, Option<usize>, usize, u32, u32) =
            serde_json::from_str(line).unwrap();
        let units: Vec<_> = source.encode_utf16().collect();
        let err = match strict.parse_utf16(&units) {
            Ok(_) => None,
            Err(ParseError::UnexpectedToken { offset, .. }) => Some(offset),
            Err(e) => panic!("{source}: {e}"),
        };
        assert_eq!(err, error, "strict {source}");
        let tree = go_language().parse_utf16(&units).unwrap();
        let mut stack = vec![(0, tree.root())];
        let (mut n, mut h, mut p) = (0, 2166136261u32, 2166136261u32);
        while let Some((d, node)) = stack.pop() {
            n += 1;
            for x in [
                d,
                u32::from(node.term()),
                node.range().start as u32,
                node.range().end as u32,
            ] {
                h = (h ^ x).wrapping_mul(16777619);
            }
            p = (p ^ u32::from(node.is_packed())).wrapping_mul(16777619);
            stack.extend(node.children().rev().map(|c| (d + 1, c)));
        }
        assert_eq!((n, h, p), (count, hash, packed), "{source}");
    }
}
