use codemirror_rs::{
    language::{
        go::go_syntax_utf16,
        lezer::{ParseError, SyntaxTree},
    },
    language_data::{NativeSyntax, attached_language_snapshot, go_language},
    utf16::{EditorSelection, EditorState, TextInput},
};
use serde_json::Value;

#[path = "fixtures/cold_named_layout.rs"]
mod cold_named_layout;
use cold_named_layout::layout;
#[path = "fixtures/cold_buffer_hash.rs"]
mod cold_buffer_hash;

#[test]
fn deep_forks_match_the_pinned_go_parser() {
    for line in include_str!("fixtures/go_deep_calls.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let depth = row["depth"].as_u64().unwrap() as usize;
        let split = row["split"].as_u64().unwrap() as usize;
        let arg = row["arg"].as_str().unwrap();
        let stem = row["stem"].as_str().unwrap();
        let (full, ranged) = (row["full"].clone(), row["ranged"].clone());
        let source = format!("var v={}{arg}{}\n", stem.repeat(depth), ")".repeat(depth));
        let input = format!("> {}> {}", &source[..split], &source[split..]);
        let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        let ranges = [2..2 + split, 4 + split..input.len()];
        for strict in [false, true] {
            let language = go_language().configure(Some(strict), None);
            if strict && arg.ends_with('.') {
                let offsets = &row["offsets"];
                let offset = |error| match error {
                    ParseError::UnexpectedToken { offset, .. } => offset,
                    other => panic!("unexpected strict error: {other:?}"),
                };
                assert_eq!(
                    offset(language.parse(&source).unwrap_err()) as u64,
                    offsets[0].as_u64().unwrap()
                );
                assert_eq!(
                    offset(language.parse_utf16(&units(&source)).unwrap_err()) as u64,
                    offsets[0].as_u64().unwrap()
                );
                assert_eq!(
                    offset(
                        language
                            .parse_utf16_ranges(&units(&input), &ranges)
                            .unwrap_err()
                    ) as u64,
                    offsets[1].as_u64().unwrap()
                );
                continue;
            }
            let check = |tree: &SyntaxTree, disjoint: bool| {
                assert_eq!(
                    &layout(tree),
                    if disjoint { &ranged } else { &full },
                    "{depth} {arg} strict={strict} disjoint={disjoint}"
                );
                assert_eq!(
                    u64::from(cold_buffer_hash::packed(tree)),
                    row["buffers"][usize::from(disjoint)].as_u64().unwrap(),
                    "buffers {depth} {arg} strict={strict} disjoint={disjoint}"
                );
            };
            let raw = language.parse(&source).unwrap();
            check(&raw, false);
            if arg.ends_with('.') {
                // λ has one UTF-16 unit and two bytes. The unchanged unit
                // layout is the oracle for the byte projection, not its input.
                let unicode = source.replacen("var v=", "var λ=", 1);
                let unit_tree = language.parse_utf16(&units(&unicode)).unwrap();
                check(&unit_tree, false);
                let bytes = language.parse(&unicode).unwrap();
                let byte = |unit| if unit <= 4 { unit } else { unit + 1 };
                let mut pairs = vec![(bytes.root(), unit_tree.root())];
                while let Some((a, b)) = pairs.pop() {
                    let r = b.range();
                    assert_eq!(
                        (a.term(), a.range(), a.is_packed()),
                        (b.term(), byte(r.start)..byte(r.end), b.is_packed())
                    );
                    assert_eq!(a.children().len(), b.children().len());
                    pairs.extend(a.children().zip(b.children()));
                }
            }
            let attached =
                codemirror_rs::EditorState::with_extensions(&source, language.extension()).unwrap();
            let snapshot = attached_language_snapshot(&attached).unwrap();
            let NativeSyntax::Go(doc) = snapshot.syntax() else {
                panic!("expected Go")
            };
            assert_eq!(doc.is_recovered(), !row["offsets"].is_null());
            let mut pairs = vec![(doc.root(), raw.root())];
            while let Some((editor, named)) = pairs.pop() {
                assert_eq!(
                    (editor.term(), editor.range()),
                    (named.term(), named.range())
                );
                assert_eq!(editor.children().len(), named.children().len());
                pairs.extend(editor.children().zip(named.children()));
            }
            let mut bytes = language.parse_job(codemirror_rs::Text::new(source.as_str()));
            loop {
                let step = bytes.advance(source.len(), 8).unwrap();
                if let Some(output) = step.output {
                    assert!(output.complete);
                    check(&output.tree, false);
                    break;
                }
                assert!(step.rounds > 0);
            }
            check(&language.parse_utf16(&units(&source)).unwrap(), false);
            check(
                &language
                    .parse_utf16_ranges(&units(&input), &ranges)
                    .unwrap(),
                true,
            );
            let state = EditorState::new_with_extensions(
                TextInput::Units(&units(&source)),
                EditorSelection::single(0, 0),
                language.utf16_extension(),
            )
            .unwrap();
            check(go_syntax_utf16(&state).unwrap().unwrap().tree(), false);
            let mut job = language.parse_job_utf16(units(&source));
            let output = loop {
                let step = job.advance(source.len(), 1).unwrap();
                if let Some(output) = step.output {
                    break output;
                }
                assert!(step.rounds > 0);
            };
            assert!(output.complete);
            check(&output.tree, false);
        }
    }
}
