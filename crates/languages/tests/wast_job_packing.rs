use codemirror_languages::language::wast::wast_syntax_utf16;
use codemirror_languages::{language::lezer::SyntaxTree, language_data::wast_language};
use codemirror_state::Text;
use codemirror_state::utf16::{EditorSelection, EditorState, TextInput};
use serde_json::Value;

fn signature(tree: &SyntaxTree) -> [u32; 2] {
    projected_signature(tree, |at| at)
}

fn projected_signature(tree: &SyntaxTree, unit_at: impl Fn(usize) -> usize) -> [u32; 2] {
    let mut stack = vec![(0, tree.root())];
    let mut nodes = 0;
    let mut hash = 2_166_136_261u32;
    while let Some((depth, n)) = stack.pop() {
        nodes += 1;
        let r = n.range();
        for word in [
            depth,
            usize::from(n.term()),
            unit_at(r.start),
            unit_at(r.end),
            usize::from(n.is_packed()),
        ] {
            hash = (hash ^ word as u32).wrapping_mul(16_777_619);
        }
        stack.extend(n.children().rev().map(|child| (depth + 1, child)));
    }
    [nodes, hash]
}

#[test]
fn cold_stages_and_eof_preserve_each_named_nodes_packed_flag() {
    for line in include_str!("fixtures/wast_job_packing.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let depth = serde_json::from_value(case["depth"].clone()).unwrap();
        let fill = serde_json::from_value(case["fill"].clone()).unwrap();
        let strict = case["strict"].as_bool().unwrap();
        let full: [u32; 2] = serde_json::from_value(case["full"].clone()).unwrap();
        let stages: Vec<(usize, [u32; 2])> =
            serde_json::from_value(case["stages"].clone()).unwrap();
        let source = format!(
            "{}i32 \"{}🦀\"{}",
            "(".repeat(depth),
            "x".repeat(fill),
            ")".repeat(depth)
        );
        let units = source.encode_utf16().collect::<Vec<_>>();
        let lang = wast_language().configure(Some(strict), None);
        assert_eq!(
            signature(&lang.parse_utf16(&units).unwrap()),
            full,
            "direct strict={}, depth={}",
            strict,
            depth
        );
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            lang.utf16_extension(),
        )
        .unwrap();
        let installed = wast_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(
            signature(installed.tree()),
            full,
            "installed strict={strict}, depth={depth}"
        );
        let mut byte_at = vec![None; units.len() + 1];
        let mut unit_at = vec![None; source.len() + 1];
        let mut pos = 0;
        for (at, ch) in source.char_indices() {
            byte_at[pos] = Some(at);
            unit_at[at] = Some(pos);
            pos += ch.len_utf16();
        }
        byte_at[pos] = Some(source.len());
        unit_at[source.len()] = Some(units.len());
        let bytes = |tree: &SyntaxTree| projected_signature(tree, |at| unit_at[at].unwrap());
        assert_eq!(
            bytes(&lang.parse(&source).unwrap()),
            full,
            "direct bytes strict={strict}, depth={depth}"
        );
        let mut byte_job = lang.parse_job(Text::new(&source));
        let mut job = lang.parse_job_utf16(units.clone());
        for (cut, expected) in stages {
            if let Some(at) = byte_at[cut] {
                let stage = byte_job.advance(at, usize::MAX).unwrap().output.unwrap();
                assert_eq!(
                    bytes(&stage.tree),
                    expected,
                    "byte cutoff={at}, strict={strict}, depth={depth}"
                );
            }
            let stage = job.advance(cut, usize::MAX).unwrap().output.unwrap();
            assert!(!stage.complete);
            assert_eq!(
                signature(&stage.tree),
                expected,
                "strict={}, depth={}, cutoff={cut}",
                strict,
                depth
            );
        }
        let end = job
            .advance(units.len(), usize::MAX)
            .unwrap()
            .output
            .unwrap();
        assert!(end.complete);
        assert_eq!(signature(&end.tree), full);
        let end = byte_job
            .advance(source.len(), usize::MAX)
            .unwrap()
            .output
            .unwrap();
        assert!(end.complete);
        assert_eq!(bytes(&end.tree), full);
    }
}
